//! Text-level screening of an SVG before `usvg` parses it: `usvg` expands references while
//! parsing, so a few nested ones in a small file can take forever or exhaust memory.

use crate::svg::{MAX_SVG_DEPTH, MAX_SVG_EXPANDED_NODES, MAX_SVG_NODES, MAX_SVG_XML_ELEMENTS};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SvgPreflight {
    pub(crate) has_text: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefKind {
    /// `mask`, `clip-path`, `filter` or a non-`<use>` `href`: expanded once per element.
    Once,
    /// `fill` or `stroke`: inherited, so expanded for every element of the subtree.
    Paint,
    /// `marker*`: inherited, and expanded for every vertex of the subtree.
    Marker,
}

type UrlRef = (RefKind, String);

/// One reference to `target`, expanded `times` times plus once per element (or vertex, for
/// markers) of every `<use>` target in `per_use`, which inherits the property too.
#[derive(Clone)]
struct Expansion {
    target: String,
    times: u64,
    per_use: Vec<String>,
    marker: bool,
}

#[derive(Default)]
struct Definition {
    weight: u64,
    vertices: u64,
    uses: Vec<String>,
    expansions: Vec<Expansion>,
}

struct Frame {
    id: Option<String>,
    is_defs: bool,
    is_server: bool,
    refs: Vec<UrlRef>,
    def: Definition,
}

impl Definition {
    fn expansion(&self, (kind, target): &UrlRef) -> Expansion {
        let (times, per_use) = match kind {
            RefKind::Once => (1, Vec::new()),
            RefKind::Paint => (self.weight, self.uses.clone()),
            RefKind::Marker => (self.vertices, self.uses.clone()),
        };
        Expansion {
            target: target.clone(),
            times,
            per_use,
            marker: *kind == RefKind::Marker,
        }
    }

    fn absorb(&mut self, child: Definition) {
        self.weight = self.weight.saturating_add(child.weight);
        self.vertices = self.vertices.saturating_add(child.vertices);
        self.uses.extend(child.uses);
        self.expansions.extend(child.expansions);
    }
}

fn is_reference_server(tag: &str) -> bool {
    ["pattern", "mask", "clipPath", "marker", "filter"]
        .iter()
        .any(|t| tag.eq_ignore_ascii_case(t))
}

/// Closes `frame`: records it under its id and folds it into its parent (or `root`).
fn close(
    mut frame: Frame,
    stack: &mut [Frame],
    root: &mut Definition,
    defs: &mut HashMap<String, Definition>,
) {
    for r in &frame.refs {
        let expansion = frame.def.expansion(r);
        frame.def.expansions.push(expansion);
    }
    if let Some(id) = frame.id {
        let mut def = Definition {
            weight: frame.def.weight,
            vertices: frame.def.vertices,
            uses: frame.def.uses.clone(),
            expansions: frame.def.expansions.clone(),
        };
        if frame.is_server {
            // The content of a pattern, mask or marker inherits from where it is written.
            for r in stack.iter().flat_map(|f| &f.refs) {
                if r.0 != RefKind::Once {
                    let expansion = def.expansion(r);
                    def.expansions.push(expansion);
                }
            }
        }
        defs.insert(id, def);
    }
    if !frame.is_defs {
        stack
            .last_mut()
            .map_or(root, |p| &mut p.def)
            .absorb(frame.def);
    }
}

/// XML pre-screen that rejects DTD entity declarations, excessive element counts and nesting,
/// deep `<use>` chains, and expansion bombs before `usvg` runs. Also reports whether the SVG
/// contains `<text>` elements.
pub(crate) fn preflight_svg_xml(text: &str, label: &str) -> Result<SvgPreflight, String> {
    if contains_ascii_case_insensitive(text.as_bytes(), b"<!entity") {
        return Err(format!(
            "{label}: SVG DTD entity declarations are refused for security"
        ));
    }
    let css = CssRefs::collect(text);
    let mut element_count = 0usize;
    let mut has_text = false;
    let mut stack: Vec<Frame> = Vec::new();
    let mut root = Definition::default();
    let mut defs: HashMap<String, Definition> = HashMap::new();
    let mut gradients: HashSet<String> = HashSet::new();

    let mut at = 0;
    while let Some(tag) = next_tag(text, &mut at) {
        if tag.closing {
            if let Some(frame) = stack.pop() {
                close(frame, &mut stack, &mut root, &mut defs);
            }
            continue;
        }
        element_count += 1;
        if element_count > MAX_SVG_XML_ELEMENTS {
            return Err(format!(
                "{label}: SVG exceeds maximum XML element count ({MAX_SVG_XML_ELEMENTS})"
            ));
        }
        has_text |= tag.name.eq_ignore_ascii_case("text");
        let is_use = tag.name.eq_ignore_ascii_case("use");
        let id = extract_xml_attr(tag.attrs, "id");
        if let Some(id) = &id
            && tag.name.to_ascii_lowercase().ends_with("gradient")
        {
            gradients.insert(id.clone());
        }
        let mut refs = attr_refs(tag.attrs);
        css.extend_matching(&mut refs, tag.name, id.as_deref(), tag.attrs);
        let hrefs = extract_xml_href_targets(tag.attrs);
        let uses = if is_use {
            hrefs
        } else {
            refs.extend(hrefs.into_iter().map(|t| (RefKind::Once, t)));
            Vec::new()
        };
        let frame = Frame {
            is_defs: tag.name.eq_ignore_ascii_case("defs"),
            is_server: is_reference_server(tag.name),
            id,
            refs,
            def: Definition {
                weight: 1,
                vertices: vertex_estimate(tag.attrs),
                uses,
                expansions: Vec::new(),
            },
        };
        if tag.self_closing {
            close(frame, &mut stack, &mut root, &mut defs);
        } else {
            if stack.len() >= MAX_SVG_DEPTH as usize {
                return Err(format!(
                    "{label}: SVG exceeds maximum element nesting depth ({MAX_SVG_DEPTH})"
                ));
            }
            stack.push(frame);
        }
    }
    while let Some(frame) = stack.pop() {
        close(frame, &mut stack, &mut root, &mut defs);
    }

    root.weight = element_count as u64;
    let mut expander = Expander {
        defs: &defs,
        gradients: &gradients,
        used: HashMap::new(),
        total: HashMap::new(),
        visiting: HashSet::new(),
        label,
    };
    let used = expander.used_by(&root, 0)?;
    expander.total_of(&root, used, 0)?;
    Ok(SvgPreflight { has_text })
}

/// Size of a definition once its `<use>` references are expanded.
#[derive(Clone, Copy)]
struct Used {
    weight: u64,
    vertices: u64,
    depth: usize,
}

/// Memoized expansion of the reference graph. Recursion stops at [`MAX_SVG_DEPTH`].
struct Expander<'a> {
    defs: &'a HashMap<String, Definition>,
    gradients: &'a HashSet<String>,
    used: HashMap<&'a str, Used>,
    total: HashMap<&'a str, (u64, usize)>,
    visiting: HashSet<&'a str>,
    label: &'a str,
}

impl<'a> Expander<'a> {
    fn check_depth(&self, depth: usize) -> Result<(), String> {
        if depth > MAX_SVG_DEPTH as usize {
            return Err(format!(
                "{}: SVG `<use>` or `url()` reference depth exceeds safe limit ({MAX_SVG_DEPTH})",
                self.label
            ));
        }
        Ok(())
    }

    fn used(&mut self, id: &'a str, level: usize) -> Result<Used, String> {
        let leaf = Used {
            weight: 1,
            vertices: 0,
            depth: 1,
        };
        if let Some(&known) = self.used.get(id) {
            self.check_depth(level + known.depth)?;
            return Ok(known);
        }
        let Some(def) = self.defs.get(id) else {
            return Ok(leaf);
        };
        self.check_depth(level + 1)?;
        if !self.visiting.insert(id) {
            return Ok(leaf);
        }
        let result = self.used_by(def, level + 1);
        self.visiting.remove(id);
        let result = result?;
        self.used.insert(id, result);
        Ok(result)
    }

    fn used_by(&mut self, def: &'a Definition, level: usize) -> Result<Used, String> {
        let mut out = Used {
            weight: def.weight,
            vertices: def.vertices,
            depth: 1,
        };
        for target in &def.uses {
            let inner = self.used(target, level)?;
            out.weight = out.weight.saturating_add(inner.weight);
            out.vertices = out.vertices.saturating_add(inner.vertices);
            out.depth = out.depth.max(inner.depth + 1);
            if out.weight > MAX_SVG_NODES as u64 {
                return Err(format!(
                    "{}: SVG `<use>` expansion exceeds safe limit ({MAX_SVG_NODES})",
                    self.label
                ));
            }
        }
        Ok(out)
    }

    fn total(&mut self, id: &'a str, level: usize) -> Result<(u64, usize), String> {
        if self.gradients.contains(id) {
            return Ok((0, 0));
        }
        if let Some(&known) = self.total.get(id) {
            self.check_depth(level + known.1)?;
            return Ok(known);
        }
        let Some(def) = self.defs.get(id) else {
            return Ok((0, 0));
        };
        self.check_depth(level + 1)?;
        let used = self.used(id, 0)?;
        if !self.visiting.insert(id) {
            return Ok((0, 0));
        }
        let result = self.total_of(def, used, level + 1);
        self.visiting.remove(id);
        let result = result?;
        self.total.insert(id, result);
        Ok(result)
    }

    /// Nodes built for `def` with every reference expanded, and the depth of those references.
    fn total_of(
        &mut self,
        def: &'a Definition,
        used: Used,
        level: usize,
    ) -> Result<(u64, usize), String> {
        let mut sum = used.weight;
        let mut depth = used.depth;
        for target in &def.uses {
            let (inner, inner_depth) = self.total(target, level)?;
            let own = self.used(target, 0)?.weight;
            sum = sum.saturating_add(inner.saturating_sub(own));
            depth = depth.max(inner_depth + 1);
            self.check_total(sum)?;
        }
        for expansion in &def.expansions {
            let (inner, inner_depth) = self.total(&expansion.target, level)?;
            if inner == 0 {
                continue;
            }
            let mut times = expansion.times;
            for target in &expansion.per_use {
                let used = self.used(target, 0)?;
                times = times.saturating_add(if expansion.marker {
                    used.vertices
                } else {
                    used.weight
                });
            }
            sum = sum.saturating_add(inner.saturating_mul(times));
            depth = depth.max(inner_depth + 1);
            self.check_total(sum)?;
        }
        Ok((sum, depth))
    }

    fn check_total(&self, sum: u64) -> Result<(), String> {
        if sum > MAX_SVG_EXPANDED_NODES {
            return Err(format!(
                "{}: SVG pattern, mask, clip path, marker or filter expansion exceeds safe limit ({MAX_SVG_EXPANDED_NODES})",
                self.label
            ));
        }
        Ok(())
    }
}

struct Tag<'a> {
    /// Local name, without its namespace prefix.
    name: &'a str,
    attrs: &'a str,
    closing: bool,
    self_closing: bool,
}

/// Next element tag at or after `at`, skipping comments, CDATA and declarations.
fn next_tag<'a>(text: &'a str, at: &mut usize) -> Option<Tag<'a>> {
    let bytes = text.as_bytes();
    loop {
        *at += text[*at..].find('<')?;
        let rest = &text[*at..];
        let skipped = [
            ("<!--", "-->"),
            ("<![CDATA[", "]]>"),
            ("<?", ">"),
            ("<!", ">"),
        ]
        .iter()
        .find(|(open, _)| rest.starts_with(open));
        if let Some((open, end)) = skipped {
            *at += open.len() + rest[open.len()..].find(end)? + end.len();
            continue;
        }
        let start = *at + 1;
        let mut quote: Option<u8> = None;
        let len = bytes[start..].iter().position(|&b| {
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None => return b == b'>',
            }
            false
        })?;
        *at = start + len + 1;
        let inner = text[start..start + len].trim();
        if inner.is_empty() {
            continue;
        }
        let closing = inner.starts_with('/');
        let body = inner.trim_matches('/').trim();
        let name_end = body
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(body.len());
        return Some(Tag {
            name: local_name(&body[..name_end]),
            attrs: &body[name_end..],
            closing,
            self_closing: inner.ends_with('/'),
        });
    }
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Upper estimate of the vertices drawn by a `d` or `points` attribute, or by a basic shape.
fn vertex_estimate(attrs: &str) -> u64 {
    let mut vertices = 1u64;
    for_each_xml_attr(attrs, |name, val| {
        if name == "d" || name == "points" {
            let mut in_number = false;
            let mut numbers = 0u64;
            for b in val.bytes() {
                let starts = matches!(b, b'+' | b'-') || (!in_number && b.is_ascii_digit());
                numbers += u64::from(starts);
                in_number = b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-');
            }
            vertices = vertices.max(numbers);
        }
        true
    });
    vertices
}

fn ref_kind(property: &str) -> RefKind {
    let property = property.trim().to_ascii_lowercase();
    if property == "fill" || property == "stroke" {
        RefKind::Paint
    } else if property.starts_with("marker") {
        RefKind::Marker
    } else {
        RefKind::Once
    }
}

/// Targets of every `url(#id)` in `value`.
fn url_targets(value: &str) -> impl Iterator<Item = String> + '_ {
    value.split("url(").skip(1).filter_map(|rest| {
        let inner = rest.split(')').next()?;
        let target = inner
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .trim()
            .strip_prefix('#')?;
        (!target.is_empty()).then(|| target.to_owned())
    })
}

/// References in the `property: value; ...` list of a `style` attribute or a CSS rule.
fn declaration_refs(declarations: &str) -> Vec<UrlRef> {
    declarations
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .flat_map(|(property, value)| {
            let kind = ref_kind(property);
            url_targets(value).map(move |t| (kind, t))
        })
        .collect()
}

fn attr_refs(attrs: &str) -> Vec<UrlRef> {
    let mut refs = Vec::new();
    for_each_xml_attr(attrs, |name, val| {
        let val = decode_xml_entities(val);
        if name == "style" {
            refs.extend(declaration_refs(&val));
        } else {
            refs.extend(url_targets(&val).map(|t| (ref_kind(name), t)));
        }
        true
    });
    refs
}

/// References set by `<style>` rules, keyed by the simplest part of the selector that can match:
/// `.class`, `#id`, a tag name, or `*`. Combinators are ignored, which only over-estimates.
#[derive(Default)]
struct CssRefs(HashMap<String, Vec<UrlRef>>);

impl CssRefs {
    fn collect(text: &str) -> Self {
        let mut out = Self::default();
        let mut at = 0;
        while let Some(tag) = next_tag(text, &mut at) {
            if tag.closing || tag.self_closing || !tag.name.eq_ignore_ascii_case("style") {
                continue;
            }
            let content = &text[at..];
            let content = content.find("</").map_or(content, |end| &content[..end]);
            out.add_sheet(&decode_xml_entities(content));
        }
        out
    }

    fn add_sheet(&mut self, sheet: &str) {
        for rule in sheet.split('}') {
            // `rsplit` also unwraps rules nested in an at-rule such as `@media`.
            let mut parts = rule.rsplit('{');
            let (Some(body), Some(selectors)) = (parts.next(), parts.next()) else {
                continue;
            };
            let refs = declaration_refs(body);
            if refs.is_empty() {
                continue;
            }
            for selector in selectors.split(',') {
                let key = selector_key(selector);
                self.0.entry(key).or_default().extend(refs.iter().cloned());
            }
        }
    }

    fn extend_matching(&self, refs: &mut Vec<UrlRef>, tag: &str, id: Option<&str>, attrs: &str) {
        if self.0.is_empty() {
            return;
        }
        let classes = extract_xml_attr(attrs, "class").unwrap_or_default();
        let keys = classes
            .split_ascii_whitespace()
            .map(|c| format!(".{c}"))
            .chain(id.map(|i| format!("#{i}")))
            .chain([tag.to_owned(), "*".to_owned()]);
        for key in keys {
            if let Some(found) = self.0.get(&key) {
                refs.extend(found.iter().cloned());
            }
        }
    }
}

fn selector_key(selector: &str) -> String {
    let last = selector
        .trim()
        .rsplit(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '+' | '~'))
        .next()
        .unwrap_or("");
    let name_end = |s: &str| s.find(['.', '#', '[', ':']).unwrap_or(s.len());
    for mark in ['.', '#'] {
        if let Some(at) = last.find(mark) {
            let name = &last[at + 1..];
            return format!("{mark}{}", &name[..name_end(name)]);
        }
    }
    let tag = &last[..name_end(last)];
    if tag.is_empty() { "*" } else { tag }.to_owned()
}

fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn decode_xml_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
        } else {
            out.push('&');
            out.push_str(entity);
            out.push(';');
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn for_each_xml_attr<'a>(attrs: &'a str, mut f: impl FnMut(&'a str, &'a str) -> bool) {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let q = bytes[i];
        if q != b'"' && q != b'\'' {
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let val = &attrs[val_start..i];
        i += 1;
        if !f(name, val) {
            break;
        }
    }
}

fn extract_xml_attr(attrs: &str, wanted: &str) -> Option<String> {
    let mut found = None;
    for_each_xml_attr(attrs, |name, val| {
        if name.eq_ignore_ascii_case(wanted) {
            found = Some(decode_xml_entities(val));
            return false;
        }
        true
    });
    found
}

fn is_href_attr_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("href")
        || name
            .rsplit_once(':')
            .is_some_and(|(prefix, local)| !prefix.is_empty() && local.eq_ignore_ascii_case("href"))
}

fn extract_xml_href_targets(attrs: &str) -> Vec<String> {
    let mut targets = Vec::new();
    for_each_xml_attr(attrs, |name, val| {
        if is_href_attr_name(name) {
            let decoded = decode_xml_entities(val);
            if let Some(target) = decoded.trim().strip_prefix('#')
                && !target.is_empty()
                && !targets.iter().any(|t| t == target)
            {
                targets.push(target.to_owned());
            }
        }
        true
    });
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(body: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400">{body}</svg>"#)
    }

    /// `levels` definitions, each one built by `level` from the previous one's id.
    fn nested(tag: &str, levels: usize, level: impl Fn(&str) -> String) -> String {
        let mut out = format!(r#"<{tag} id="p0"><rect width="1" height="1"/></{tag}>"#);
        for k in 1..=levels {
            let inner = level(&format!("p{}", k - 1));
            out.push_str(&format!(r#"<{tag} id="p{k}">{inner}</{tag}>"#));
        }
        out
    }

    fn refusal(svg: &str) -> String {
        preflight_svg_xml(svg, "bomb.svg").expect_err("the bomb must be refused")
    }

    #[test]
    fn refuses_nested_pattern_mask_clip_and_filter_bombs() {
        for (tag, property) in [
            ("pattern", "fill"),
            ("pattern", "stroke"),
            ("mask", "mask"),
            ("clipPath", "clip-path"),
            ("mask", "filter"),
        ] {
            let bomb = nested(tag, 12, |prev| {
                format!(r##"<rect width="9" height="9" {property}="url(#{prev})"/>"##).repeat(10)
            });
            let svg = doc(&format!(
                r##"<defs>{bomb}</defs><rect width="9" height="9" {property}="url( '#p12' )"/>"##
            ));
            assert!(refusal(&svg).contains("expansion"), "{tag} {property}");
        }
    }

    #[test]
    fn refuses_bombs_whose_paint_is_inherited_or_comes_from_css() {
        let rects = r#"<rect width="9" height="9"/>"#.repeat(10);
        let on_group = nested("pattern", 12, |prev| {
            format!(r##"<g style="opacity:1; fill:url(#{prev})">{rects}</g>"##)
        });
        let through_use = nested("pattern", 12, |prev| {
            format!(r##"<use href="#ten" fill="url(#{prev})"/>"##)
        });
        let from_css = nested("pattern", 12, |prev| {
            format!(r#"<g class="x c-{prev}">{rects}</g>"#)
        });
        let css: String = (0..12)
            .map(|k| format!("@media all {{ g > .c-p{k}, .other {{ fill: url(\"#p{k}\") }} }}"))
            .collect();
        for body in [
            on_group,
            format!(r#"<g id="ten">{rects}</g>{through_use}"#),
            format!("<style><![CDATA[{css}]]></style>{from_css}"),
        ] {
            let svg = doc(&format!(
                r##"<defs>{body}</defs><rect width="9" height="9" fill="url(#p12)"/>"##
            ));
            assert!(refusal(&svg).contains("expansion"));
        }
        // A pattern's content inherits from the element the pattern is written in.
        let mut enclosing = nested("pattern", 0, |_| String::new());
        for k in 1..=12 {
            enclosing.push_str(&format!(
                r##"<g fill="url(#p{})"><pattern id="p{k}">{rects}</pattern></g>"##,
                k - 1
            ));
        }
        let svg = doc(&format!(
            r##"<defs>{enclosing}</defs><rect fill="url(#p12)"/>"##
        ));
        assert!(refusal(&svg).contains("expansion"));
    }

    #[test]
    fn refuses_a_large_marker_on_a_path_with_many_vertices() {
        let content = r#"<rect width="1" height="1"/>"#.repeat(400);
        let line = "L1-2".repeat(5_000);
        let marker = format!(r#"<marker id="m">{content}</marker>"#);
        let direct = format!(r##"<path d="M0 0{line}" marker-mid="url(#m)"/>"##);
        let through_use = format!(
            r##"<defs><path id="line" d="M0 0{line}"/></defs><use marker="url(#m)" href="#line"/>"##
        );
        for body in [direct, through_use] {
            assert!(refusal(&doc(&format!("{marker}{body}"))).contains("expansion"));
        }
    }

    #[test]
    fn accepts_large_ordinary_drawings_and_reference_cycles() {
        let gradient =
            r#"<linearGradient id="g"><stop offset="0"/><stop offset="1"/></linearGradient>"#;
        let clip = r#"<clipPath id="c"><rect width="400" height="400"/></clipPath>"#;
        let shapes = r##"<path d="M0 0L9 9" class="a" clip-path="url(#c)"/>"##.repeat(20_000);
        let drawing = doc(&format!(
            "<style>.a {{ fill: url(#g) }}</style><defs>{gradient}{clip}</defs>{shapes}"
        ));
        preflight_svg_xml(&drawing, "drawing.svg").expect("an ordinary drawing");

        let chart = doc(&format!(
            r##"<marker id="dot"><circle r="1"/></marker><path d="M0 0{}" marker-mid="url(#dot)"/>"##,
            "L10.5-2.5".repeat(10_000)
        ));
        preflight_svg_xml(&chart, "chart.svg").expect("a chart with markers");

        let cycle = doc(
            r##"<pattern id="a"><rect fill="url(#b)"/></pattern><pattern id="b"><rect fill="url(#a)"/></pattern><rect fill="url(#a)"/>"##,
        );
        preflight_svg_xml(&cycle, "cycle.svg").expect("a cycle ends");
    }
}
