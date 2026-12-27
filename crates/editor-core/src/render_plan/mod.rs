mod builder;
mod hash;
#[cfg(kani)]
mod kani_proofs;
mod scene3d_hash;
mod sha256;
mod style;
pub use style::hash_static_layer_style;
#[cfg(test)]
mod tests;
mod visual_hashes;

pub use builder::compile_render_graph;
pub use sha256::sha256_hex;
pub(crate) use visual_hashes::visual_frame_hashes;

use std::collections::VecDeque;
use std::fmt;

/// Deterministic 256-bit Merkle content hash for a [`RenderNode`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentHash(pub [u8; 32]);

impl ContentHash {
    pub const ZERO: Self = Self([0u8; 32]);

    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        let (chunks, _) = bytes.as_chunks::<2>();
        for (idx, pair) in chunks.iter().enumerate() {
            let hi = hex_nibble(pair[0])?;
            let lo = hex_nibble(pair[1])?;
            out[idx] = (hi << 4) | lo;
        }
        Some(Self(out))
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", self.to_hex())
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Reserved key inside `media_fingerprints` holding the content/metadata fingerprint of a custom
/// `.ocio` config file so edits to the `.ocio` file invalidate every colour-managed render node.
pub const COLOR_CONFIG_FINGERPRINT_KEY: &str = "__color_config__";

/// Key inside `media_fingerprints` holding the host file fingerprint of a resolved cleaned shadow
/// piece so deleting or replacing a piece on disk invalidates cached render nodes.
pub fn shadow_piece_fingerprint_key(media_id: &str, piece: &crate::project::ShadowPiece) -> String {
    format!(
        "__shadow__:{media_id}:{}:{}:{}",
        piece.job_id, piece.start_frame, piece.frames
    )
}

fn hash_shadow_piece(h: &mut sha256::Sha256, sp: &crate::project::ShadowPiece) {
    h.str(&sp.job_id);
    h.i64_le(sp.start_frame);
    h.i64_le(sp.frames);
    h.option_str(sp.file_name.as_deref());
    h.option_str(sp.path.as_deref());
    if let Some(patch) = &sp.patch {
        h.str("stacked-patch");
        h.u32_le(patch.width);
        h.u32_le(patch.height);
        for &[x, y] in &patch.origins {
            h.u32_le(x);
            h.u32_le(y);
        }
    }
}

fn hash_shadow_piece_with_fp(
    h: &mut sha256::Sha256,
    media_id: &str,
    sp: &crate::project::ShadowPiece,
    fps: &std::collections::HashMap<String, MediaFingerprint>,
) {
    hash_shadow_piece(h, sp);
    if let Some(fp) = fps.get(&shadow_piece_fingerprint_key(media_id, sp)) {
        h.u8(1);
        h.str(&fp.path);
        h.u64_le(fp.byte_len);
        h.u64_le(fp.modified_unix_secs);
        h.u32_le(fp.modified_nanos);
    } else {
        h.u8(0);
    }
}

/// Host file fingerprint passed cleanly across the pure `editor-core` boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFingerprint {
    pub path: String,
    pub byte_len: u64,
    pub modified_unix_secs: u64,
    pub modified_nanos: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RenderNodeId(pub usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderGraphError {
    EmptyGraph,
    MissingRoot,
    InvalidEdge {
        from: RenderNodeId,
        to: RenderNodeId,
    },
    CycleDetected,
    CompositionCycle {
        composition_id: String,
    },
}

impl fmt::Display for RenderGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGraph => f.write_str("render graph has no nodes"),
            Self::MissingRoot => f.write_str("render graph has no root output node"),
            Self::InvalidEdge { from, to } => {
                write!(f, "invalid edge from node {} to {}", from.0, to.0)
            }
            Self::CycleDetected => f.write_str("cycle detected in render graph"),
            Self::CompositionCycle { composition_id } => {
                write!(
                    f,
                    "composition `{composition_id}` recursively references itself"
                )
            }
        }
    }
}

impl std::error::Error for RenderGraphError {}

#[derive(Clone, Debug, PartialEq)]
pub enum RenderNodeKind {
    Layer {
        comp_id: Option<String>,
        draw_index: usize,
        layer_id: String,
        frame: i64,
        omit_guide_layers: bool,
        subcomp_root: Option<RenderNodeId>,
        has_effects: bool,
    },
    Transition {
        comp_id: Option<String>,
        draw_index: usize,
        transition_id: String,
        frame: i64,
        omit_guide_layers: bool,
    },
    CompositePrefix {
        comp_id: Option<String>,
        inputs: Vec<RenderNodeId>,
        canvas: (u32, u32),
        background: Option<[u8; 3]>,
    },
    Adjustment {
        comp_id: Option<String>,
        draw_index: usize,
        adjustment_id: String,
        input: RenderNodeId,
        frame: i64,
    },
    Output {
        comp_id: Option<String>,
        inputs: Vec<RenderNodeId>,
        canvas: (u32, u32),
    },
    /// The layer `layer_id` drawn alone as another layer's track matte: in its own place on a canvas-size picture,
    /// with its masks, effects and styles but no blend mode and no track matte of its own. `drawn` is false when the
    /// layer draws nothing at `frame` (outside its time, or a null): an empty matte. A dependency of the
    /// [`RenderNodeKind::Layer`] that shows through it.
    MatteSource {
        comp_id: Option<String>,
        layer_id: String,
        frame: i64,
        subcomp_root: Option<RenderNodeId>,
        drawn: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderNode {
    pub id: RenderNodeId,
    pub kind: RenderNodeKind,
    pub deps: Vec<RenderNodeId>,
    pub hash: ContentHash,
    pub cacheable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderGraph {
    pub nodes: Vec<RenderNode>,
    pub root: Option<RenderNodeId>,
    pub canvas: (u32, u32),
    pub format_tag: u32,
}

impl RenderGraph {
    pub fn node(&self, id: RenderNodeId) -> Option<&RenderNode> {
        self.nodes.get(id.0)
    }

    /// Validates DAG acyclicity, valid edge indices, and root presence via Kahn's algorithm,
    /// returning dependency-before-dependent topological order.
    pub fn validate(&self) -> Result<Vec<RenderNodeId>, RenderGraphError> {
        let count = self.nodes.len();
        if count == 0 {
            return Err(RenderGraphError::EmptyGraph);
        }
        let Some(root) = self.root else {
            return Err(RenderGraphError::MissingRoot);
        };
        if root.0 >= count {
            return Err(RenderGraphError::MissingRoot);
        }

        let mut indegree = vec![0usize; count];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); count];

        for (idx, node) in self.nodes.iter().enumerate() {
            if node.id.0 != idx {
                return Err(RenderGraphError::InvalidEdge {
                    from: node.id,
                    to: RenderNodeId(idx),
                });
            }
            for &dep in &node.deps {
                if dep.0 >= count {
                    return Err(RenderGraphError::InvalidEdge {
                        from: node.id,
                        to: dep,
                    });
                }
                if dep == node.id {
                    return Err(RenderGraphError::CycleDetected);
                }
                indegree[idx] = indegree[idx].saturating_add(1);
                dependents[dep.0].push(idx);
            }
        }

        let mut queue = VecDeque::new();
        for (idx, &deg) in indegree.iter().enumerate() {
            if deg == 0 {
                queue.push_back(idx);
            }
        }

        let mut order = Vec::with_capacity(count);
        while let Some(curr) = queue.pop_front() {
            order.push(RenderNodeId(curr));
            for &next in &dependents[curr] {
                if let Some(d) = indegree.get_mut(next) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        queue.push_back(next);
                    }
                }
            }
        }

        if order.len() != count {
            return Err(RenderGraphError::CycleDetected);
        }
        Ok(order)
    }
}
