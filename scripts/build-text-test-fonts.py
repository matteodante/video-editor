#!/usr/bin/env python3
"""Build the small fonts that editor-text's tests load, in crates/editor-text/tests/fonts/.

    python3 -I scripts/build-text-test-fonts.py [--tarballs DIR] [--out DIR]

Seven fonts are subsets of SIL OFL 1.1 faces published as Fontsource npm packages. Each tarball
comes from registry.npmjs.org at a pinned version, its SHA-256 is checked before it is opened,
and only the one font file a subset needs is read from it, in memory. `--tarballs DIR` keeps the
downloads in DIR and reuses them on the next run (they are checked again). Two colour bitmap
fonts, one `sbix` and one `CBDT`/`CBLC`, are drawn here from code alone.

Every output is plain TrueType: no WOFF, no timestamp from the build (a subset keeps its
source's `head.created`/`modified`, a drawn font gets the fixed `BITMAP_TIMESTAMP`), PNGs whose
IDAT is written as stored deflate blocks so the bytes do not depend on the zlib build. The script
checks each font (codepoints, tables, joining forms, variation, paint formats, decoded pixels),
writes the fonts, their licences and SOURCES.txt, then fails unless every font hashes to its
value in OUTPUT_SHA256. After an intended change, paste the table it prints.

Bitmap glyphs, drawn at 64 px per em (the sbix font also has a 128 px strike, the same drawing
at twice the size): image pixel (x, y) counts from the image's top-left corner, y down. A glyph's
`left` is the pen origin to the image's left edge and `top` the baseline to its top edge, in
pixels, up positive. CBDT small metrics store BearingX = left and BearingY = top (measured to the
image's top-left). sbix stores originOffsetX = left and originOffsetY = top - height (measured to
the image's bottom-left); the glyphs' outlines are empty, so their bounding box adds nothing.
SOURCES.txt lists the colours at chosen pixels; PNG colours are straight (not premultiplied).
"""

import argparse
import calendar
import hashlib
import io
import re
import struct
import sys
import tarfile
import urllib.request
import zlib
from collections import Counter
from dataclasses import dataclass
from pathlib import Path

import fontTools

FONTTOOLS_VERSION = "4.68.0"
if fontTools.version != FONTTOOLS_VERSION:
    sys.exit(f"fontTools {fontTools.version} found; this script is pinned to {FONTTOOLS_VERSION}")

from fontTools.fontBuilder import FontBuilder  # noqa: E402
from fontTools.misc.timeTools import epoch_diff  # noqa: E402
from fontTools.pens.ttGlyphPen import TTGlyphPen  # noqa: E402
from fontTools.subset import Options, Subsetter  # noqa: E402
from fontTools.ttLib import TTFont, newTable  # noqa: E402
from fontTools.ttLib.tables.BitmapGlyphMetrics import SmallGlyphMetrics  # noqa: E402
from fontTools.ttLib.tables.C_B_D_T_ import cbdt_bitmap_format_17  # noqa: E402
from fontTools.ttLib.tables.E_B_L_C_ import SbitLineMetrics, Strike, eblc_index_sub_table_1  # noqa: E402
from fontTools.ttLib.tables.otTables import PaintFormat  # noqa: E402
from fontTools.ttLib.tables.sbixGlyph import Glyph as SbixGlyph  # noqa: E402
from fontTools.ttLib.tables.sbixStrike import Strike as SbixStrike  # noqa: E402
from fontTools.varLib import instancer  # noqa: E402

EDITOR_ROOT = Path(__file__).resolve().parent.parent
FONTS_DIR = EDITOR_ROOT / "crates" / "editor-text" / "tests" / "fonts"


@dataclass(frozen=True)
class Package:
    name: str
    version: str
    sha256: str
    licence_file: str

    @property
    def url(self) -> str:
        return f"https://registry.npmjs.org/{self.name}/-/{self.name.split('/')[1]}-{self.version}.tgz"


PACKAGES = {
    "inter": Package(
        "@fontsource/inter", "5.3.0",
        "02034af8d41dcc67ac8eab88f642e129bb8a2e8922abf30229c32725f54d8fd6", "OFL-inter.txt",
    ),
    "inter-variable": Package(
        "@fontsource-variable/inter", "5.3.1",
        "4dd25405e92ba54d85757ab625583db6ceedecb32ea3a7acf5638a170a08934e", "OFL-inter.txt",
    ),
    "noto-sans-arabic": Package(
        "@fontsource/noto-sans-arabic", "5.3.1",
        "d1b94affd3689ea9157caa0b6609e567cdd4a840b299544e43441583ad877084", "OFL-noto-sans-arabic.txt",
    ),
    "noto-sans-sc": Package(
        "@fontsource/noto-sans-sc", "5.3.2",
        "99d1099540af2781b111ae3f03e09f189cb450c85e95d884c0f779d15e93d1df", "OFL-noto-sans-cjk.txt",
    ),
    "noto-color-emoji": Package(
        "@fontsource/noto-color-emoji", "5.3.4",
        "9e0a4f6589bcf054ccd6b07c676497621f0bc51d9033441696f000e51b52212e", "OFL-noto-color-emoji.txt",
    ),
}

ASCII = [chr(c) for c in range(0x20, 0x7F)]
# Fontsource's Inter `latin` file carries these and its `latin-ext` file does not, so a Turkish
# string needs both files, as with the editor's bundled Inter.
TURKISH_IN_LATIN = list("çÇöÖüÜı")
TURKISH_IN_LATIN_EXT = list("ğĞşŞİ")
CENTRAL_EUROPEAN = list("łŁąĄćĆęĘńŃśŚźŹżŻčČďĎěĚňŇřŘšŠťŤůŮžŽőŐűŰșȘțȚăĂ")
COMBINING_MARKS = ["\u0304", "\u0308"]
ARABIC = (
    [" ", "\u060c", "\u061b", "\u061f"]
    + [chr(c) for c in range(0x0621, 0x064B)]
    + [chr(c) for c in range(0x064B, 0x0653)]
    + [chr(c) for c in range(0x0660, 0x066A)]
)
CJK_STRINGS = [
    "你好世界",
    "你好\u3000世界",
    "字幕标题",
    "动画文字",
    "中文视频编辑",
    "新年快乐！",
    "欢迎，我的电影。",
    "「片头」《片尾》",
    "测试：一、二、三？",
]
CJK = sorted(set("".join(CJK_STRINGS)) | {" "})
EMOJI = [chr(c) for c in (0x1F600, 0x1F44D, 0x1F308, 0x1F3AC, 0x2764, 0x1F525, 0x1F916, 0x200D)]
EMOJI_SEQUENCES = ["\u2764\ufe0f", "\u2764\ufe0f\u200d\U0001f525"]


@dataclass(frozen=True)
class SubsetFont:
    file: str
    package: str
    member: str
    chars: list
    drop_tables: tuple = ()
    selectors: tuple = ()


SUBSETS = [
    SubsetFont("inter-latin-400.ttf", "inter", "package/files/inter-latin-400-normal.woff", ASCII + TURKISH_IN_LATIN),
    SubsetFont("inter-latin-700.ttf", "inter", "package/files/inter-latin-700-normal.woff", ASCII + TURKISH_IN_LATIN),
    SubsetFont(
        "inter-latin-ext-400.ttf", "inter", "package/files/inter-latin-ext-400-normal.woff",
        TURKISH_IN_LATIN_EXT + CENTRAL_EUROPEAN + COMBINING_MARKS,
    ),
    SubsetFont("inter-variable-latin.ttf", "inter-variable", "package/files/inter-latin-wght-normal.woff2", ASCII),
    SubsetFont(
        "noto-sans-arabic-400.ttf", "noto-sans-arabic", "package/files/noto-sans-arabic-arabic-400-normal.woff", ARABIC,
    ),
    SubsetFont(
        "noto-sans-cjk-400.ttf", "noto-sans-sc", "package/files/noto-sans-sc-chinese-simplified-400-normal.woff", CJK,
    ),
    SubsetFont(
        "noto-color-emoji-colrv1.ttf", "noto-color-emoji", "package/files/noto-color-emoji-emoji-400-normal.woff",
        EMOJI, drop_tables=("SVG ",), selectors=("\ufe0f",),
    ),
]

OUTPUT_SHA256 = {
    "inter-latin-400.ttf": "96a294b50d5b0564f0b75df2793e4b05dbe6f45f4898b12cb16901e7cae7e022",
    "inter-latin-700.ttf": "c2af7a95377a38b842b7fc0e11bb9def8d2925666a389648133139845d404bac",
    "inter-latin-ext-400.ttf": "3f38e9f1f18251fcd9c986b89fa97cd7525f0e38a9d31d754c00994dbb846028",
    "inter-variable-latin.ttf": "b68231de8886c27208f20910c734956e62cd62df911dda3ecfcb495301b827f7",
    "noto-sans-arabic-400.ttf": "6b576ef96aceff49c30f1f2e22acfc97cb3b00f096ca144dd59f9a61830cbd67",
    "noto-sans-cjk-400.ttf": "91615159c7b7dd9813595025d93d9ad824ba71cbe52956985bf3910bfbc672f9",
    "noto-color-emoji-colrv1.ttf": "9655262e41f49a6e5b3d6a48443f49e3eecbbeead8b476cb589e7ef5a4dfc959",
    "test-bitmap-sbix.ttf": "ab6392d887f44d44e985605d77ad92a2df1749251c865ef19fddea5bcf12ba02",
    "test-bitmap-cbdt.ttf": "48f20f22461dc33b2b11cf6c4b2990882c0cee0782d23e1c328eb0db1ca9e08a",
}


def fetch(package: Package, cache: Path | None) -> bytes:
    path = cache / f"{package.name[1:].replace('/', '__')}-{package.version}.tgz" if cache else None
    if path and path.exists():
        data = path.read_bytes()
    else:
        with urllib.request.urlopen(package.url, timeout=600) as response:
            data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != package.sha256:
        sys.exit(f"{package.url}: SHA-256 {digest}, expected {package.sha256}")
    if path and not path.exists():
        path.write_bytes(data)
    return data


def read_member(tarball: bytes, member: str) -> bytes:
    with tarfile.open(fileobj=io.BytesIO(tarball), mode="r:gz") as archive:
        return archive.extractfile(member).read()


def subset(source: bytes, font: SubsetFont) -> bytes:
    ttf = TTFont(io.BytesIO(source), recalcTimestamp=False, recalcBBoxes=True)
    for tag in font.drop_tables:
        del ttf[tag]
    options = Options()
    options.layout_features = ["*"]
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.notdef_outline = True
    options.glyph_names = True
    options.recalc_bounds = True
    options.recalc_timestamp = False
    options.ignore_missing_unicodes = True
    subsetter = Subsetter(options)
    subsetter.populate(unicodes=[ord(c) for c in font.chars + list(font.selectors)])
    subsetter.subset(ttf)
    ttf.flavor = None
    ttf.flavorData = None
    out = io.BytesIO()
    ttf.save(out)
    return out.getvalue()


def reserved_font_names(licence: str, ttf: TTFont) -> list:
    header = licence.split("This Font Software is licensed")[0]
    texts = [header] + [r.toUnicode() for r in ttf["name"].names if r.nameID in (0, 13, 14)]
    names = sorted({m for t in texts for m in re.findall(r"Reserved Font Names? ['\"\u201c]([^'\"\u201d]+)", t)})
    assert names or not any("Reserved Font Name" in t for t in texts), f"unparsed Reserved Font Name in {texts}"
    return names


def name(ttf: TTFont, name_id: int) -> str | None:
    return ttf["name"].getDebugName(name_id)


def gsub_lookups(ttf: TTFont, feature: str):
    gsub = ttf["GSUB"].table
    for record in gsub.FeatureList.FeatureRecord:
        if record.FeatureTag != feature:
            continue
        for index in record.Feature.LookupListIndex:
            lookup = gsub.LookupList.Lookup[index]
            for table in lookup.SubTable:
                yield table.ExtSubTable if lookup.LookupType == 7 else table


def substitutions(ttf: TTFont, feature: str) -> dict:
    """Glyph -> output glyphs of the feature's single and multiple substitution lookups."""
    mapping = {}
    for table in gsub_lookups(ttf, feature):
        for glyph, out in (getattr(table, "mapping", None) or {}).items():
            mapping.setdefault(glyph, [out] if isinstance(out, str) else out)
    return mapping


def contextual_substitutions(ttf: TTFont, feature: str) -> dict:
    """Glyph -> output glyphs of the lookups that the feature's contextual lookups call."""
    called = set()
    for table in gsub_lookups(ttf, feature):
        records = list(getattr(table, "SubstLookupRecord", None) or [])
        for set_name, rule_name in (
            ("SubRuleSet", "SubRule"), ("SubClassSet", "SubClassRule"),
            ("ChainSubRuleSet", "ChainSubRule"), ("ChainSubClassSet", "ChainSubClassRule"),
        ):
            for rule_set in filter(None, getattr(table, set_name, None) or []):
                for rule in getattr(rule_set, rule_name):
                    records += rule.SubstLookupRecord
        called |= {r.LookupListIndex for r in records}
    mapping = {}
    for index in sorted(called):
        for table in ttf["GSUB"].table.LookupList.Lookup[index].SubTable:
            for glyph, out in (getattr(table, "mapping", None) or {}).items():
                mapping.setdefault(glyph, [out] if isinstance(out, str) else out)
    return mapping


def feature_lookups(ttf: TTFont, feature: str) -> set:
    gsub = ttf["GSUB"].table
    return {i for r in gsub.FeatureList.FeatureRecord if r.FeatureTag == feature for i in r.Feature.LookupListIndex}


def ligatures(ttf: TTFont, feature: str) -> list:
    found = []
    for table in gsub_lookups(ttf, feature):
        for first, ligs in (getattr(table, "ligatures", None) or {}).items():
            found += [([first] + lig.Component, lig.LigGlyph) for lig in ligs]
    return found


def features(ttf: TTFont, tag: str) -> list:
    if tag not in ttf:
        return []
    return sorted({r.FeatureTag for r in ttf[tag].table.FeatureList.FeatureRecord})


def codepoints(chars) -> str:
    return " ".join(f"U+{ord(c):04X}" for c in chars)


def check_subset(font: SubsetFont, source: TTFont, data: bytes, notes: list) -> None:
    ttf = TTFont(io.BytesIO(data))
    cmap = ttf.getBestCmap()
    missing = [c for c in font.chars if ord(c) not in cmap]
    assert not missing, f"{font.file}: unmapped {codepoints(missing)}"
    sequences = {vs for t in ttf["cmap"].tables if t.format == 14 for vs in t.uvsDict}
    missing = [c for c in font.selectors if ord(c) not in sequences]
    assert not missing, f"{font.file}: no variation sequence with {codepoints(missing)}"
    assert ttf.flavor is None and data[:4] == b"\x00\x01\x00\x00", f"{font.file}: not plain TrueType"
    assert (ttf["head"].created, ttf["head"].modified) == (source["head"].created, source["head"].modified)
    for table in font.drop_tables:
        assert table not in ttf, f"{font.file}: {table} kept"
    check = {
        "inter-variable-latin.ttf": check_variable,
        "noto-sans-arabic-400.ttf": check_arabic,
        "noto-color-emoji-colrv1.ttf": check_emoji,
    }.get(font.file)
    if check:
        check(ttf, source, data, notes)


def check_variable(ttf: TTFont, source: TTFont, data: bytes, notes: list) -> None:
    for table in ("fvar", "gvar", "HVAR", "avar", "STAT"):
        assert table in ttf, f"variable font lost {table}"
    (axis,) = ttf["fvar"].axes
    assert (axis.axisTag, axis.minValue, axis.defaultValue, axis.maxValue) == ("wght", 100, 400, 900)
    cmap = ttf.getBestCmap()
    sample = "noW1"
    advances = {}
    for weight in (100, 400, 700, 800, 900):
        instance = instancer.instantiateVariableFont(TTFont(io.BytesIO(data)), {"wght": weight})
        advances[weight] = [instance["hmtx"][cmap[ord(c)]][0] for c in sample]
    differing = [c for i, c in enumerate(sample) if advances[400][i] != advances[800][i]]
    assert len(differing) >= 3, f"advances barely change between wght 400 and 800: {advances}"
    notes.append(f"axis: wght {axis.minValue:g}-{axis.maxValue:g}, default {axis.defaultValue:g}")
    notes.append("advances (font units, unitsPerEm 2048) of " + ", ".join(f"'{c}'" for c in sample) + ":")
    notes += [f"  wght {w}: {a}" for w, a in advances.items()]


def check_arabic(ttf: TTFont, source: TTFont, data: bytes, notes: list) -> None:
    cmap = ttf.getBestCmap()
    decompose = substitutions(ttf, "ccmp")
    forms = {tag: substitutions(ttf, tag) for tag in ("init", "medi", "fina")}

    def rasm(letter: str) -> str:
        glyph = cmap[ord(letter)]
        return decompose.get(glyph, [glyph])[0]

    def shapes(letter: str) -> dict:
        return {tag: forms[tag].get(rasm(letter), [None])[0] for tag in forms}

    dual_joining = "\u0628\u062a\u0633\u0639\u0643\u0644\u0645\u0647\u064a"
    for letter in dual_joining:
        found = shapes(letter)
        assert None not in found.values() and len({rasm(letter), *found.values()}) == 4, (
            f"U+{ord(letter):04X} lacks a joining form: {found}"
        )
    assert shapes("\u0627")["fina"] and not shapes("\u0627")["init"], "alef should join on its right only"
    lam_alef = contextual_substitutions(ttf, "rlig")
    lam, alef = shapes("\u0644"), shapes("\u0627")
    pairs = {f"lam {t}": lam[t] for t in ("init", "medi")} | {"alef fina": alef["fina"]}
    assert all(glyph in lam_alef for glyph in pairs.values()), f"rlig does not reshape lam-alef: {pairs}"
    kept = {f: (len(feature_lookups(ttf, f)), len(feature_lookups(source, f))) for f in ("ccmp", "init", "medi", "fina", "rlig", "liga")}
    notes.append(f"GSUB features: {' '.join(features(ttf, 'GSUB'))}; GPOS features: {' '.join(features(ttf, 'GPOS'))}")
    notes.append(
        "ccmp splits dotted letters into a dotless base and its dots (U+0628 -> "
        f"{' + '.join(decompose[cmap[0x0628]])}); init/medi/fina then change the base"
    )
    notes.append(
        f"checked: distinct init, medi and fina forms for {codepoints(dual_joining)}, a fina form and no init "
        "form for U+0627; the source has no isol feature (isolated forms are the cmap glyphs)"
    )
    notes.append(
        "lam-alef: rlig's contextual lookups replace "
        + ", ".join(f"{k} ({g}) with {lam_alef[g][0]}" for k, g in pairs.items())
        + "; there is no lam-alef ligature glyph"
    )
    notes.append(
        "GSUB lookups kept of the source's: " + ", ".join(f"{f} {k}/{h}" for f, (k, h) in kept.items())
        + " (the layout closure drops lookups no kept glyph reaches: rlig's for U+06BE and similar letters, "
        "and liga's only one, the U+FDF2 Allah ligature, which needs U+0670)"
    )


def paint_formats(colr, paint, seen: Counter) -> None:
    seen[PaintFormat(paint.Format).name] += 1
    if paint.Format == PaintFormat.PaintColrLayers:
        layers = colr.LayerList.Paint[paint.FirstLayerIndex:paint.FirstLayerIndex + paint.NumLayers]
        for layer in layers:
            paint_formats(colr, layer, seen)
        return
    if paint.Format == PaintFormat.PaintColrGlyph:
        base = {r.BaseGlyph: r.Paint for r in colr.BaseGlyphList.BaseGlyphPaintRecord}
        paint_formats(colr, base[paint.Glyph], seen)
        return
    for child in ("Paint", "SourcePaint", "BackdropPaint"):
        if getattr(paint, child, None) is not None:
            paint_formats(colr, getattr(paint, child), seen)


def check_emoji(ttf: TTFont, source: TTFont, data: bytes, notes: list) -> None:
    assert ttf["COLR"].version == 1 and "CPAL" in ttf, "not a COLR v1 font"
    colr = ttf["COLR"].table
    base = {r.BaseGlyph: r.Paint for r in colr.BaseGlyphList.BaseGlyphPaintRecord}
    cmap = ttf.getBestCmap()
    glyph_chars = {g: chr(c) for c, g in cmap.items()}
    total = Counter()
    notes.append("paint formats per emoji (count of each Paint in its graph):")
    rows = [(chr(c), g) for c, g in sorted(cmap.items()) if g in base]
    rows += [("".join(glyph_chars[g] for g in comps), lig) for comps, lig in ligatures(ttf, "ccmp")]
    for text, glyph in rows:
        seen = Counter()
        paint_formats(colr, base[glyph], seen)
        total += seen
        listing = ", ".join(f"{k} {v}" for k, v in sorted(seen.items()))
        notes.append(f"  {codepoints(text)} (glyph {ttf.getGlyphID(glyph)}): {listing}")
    for needed in ("PaintSolid", "PaintLinearGradient", "PaintRadialGradient"):
        assert needed in total, f"emoji subset has no {needed}"
    notes.append("paint formats in the font: " + ", ".join(sorted(total)))
    notes.append(f"COLR version {ttf['COLR'].version}, CPAL palettes {len(ttf['CPAL'].palettes)}, "
                 f"ClipList {'yes' if colr.ClipList else 'no'}; the SVG table is dropped")
    uvs = [t for t in ttf["cmap"].tables if t.format == 14]
    selectors = sorted({vs for t in uvs for vs in t.uvsDict})
    sequences = sorted((b, vs, g or "the default glyph") for t in uvs for vs, pairs in t.uvsDict.items() for b, g in pairs)
    notes.append(
        "U+FE0F has no glyph of its own; the cmap's format 14 subtable maps "
        + ", ".join(f"U+{b:04X} U+{vs:04X} to {g}" for b, vs, g in sequences)
        + f" (selectors: {', '.join(f'U+{vs:04X}' for vs in selectors)}); the ZWJ ligature in ccmp lists no U+FE0F"
    )
    notes.append("test sequences: " + "; ".join(codepoints(s) for s in EMOJI_SEQUENCES))


# Colour bitmap fonts drawn from code.

BITMAP_TIMESTAMP = calendar.timegm((2026, 12, 10, 0, 0, 0, 0, 0, 0)) - epoch_diff
BITMAP_UPM = 1024
BITMAP_PPEM = 64
TRANSPARENT = (0, 0, 0, 0)
SMILE_TOP_LEFT = (230, 40, 20, 255)
SMILE_TOP_RIGHT = (20, 90, 230, 255)
SMILE_BOTTOM = (250, 210, 30, 255)
STAR_TOP = (255, 140, 0, 255)
STAR_BOTTOM_LEFT = (30, 160, 80, 128)
STAR_BOTTOM_RIGHT = (200, 30, 160, 255)
SQUARE_FILL = (110, 40, 220, 255)
SQUARE_TOP_LEFT = (255, 255, 255, 255)
SQUARE_BOTTOM_RIGHT = (0, 0, 0, 255)
DISC_RADIUS = 28 / 64


def smile(u: float, v: float) -> tuple:
    if (u - 0.5) ** 2 + (v - 0.5) ** 2 > DISC_RADIUS**2:
        return TRANSPARENT
    if v >= 0.5:
        return SMILE_BOTTOM
    return SMILE_TOP_LEFT if u < 0.5 else SMILE_TOP_RIGHT


def star(u: float, v: float) -> tuple:
    if (u - 0.5) ** 2 + (v - 0.5) ** 2 > DISC_RADIUS**2:
        return TRANSPARENT
    if v < 0.5:
        return STAR_TOP
    return STAR_BOTTOM_LEFT if u < 0.5 else STAR_BOTTOM_RIGHT


def square(u: float, v: float) -> tuple:
    if u < 10 / 40 and v < 10 / 48:
        return SQUARE_TOP_LEFT
    if u >= 30 / 40 and v >= 38 / 48:
        return SQUARE_BOTTOM_RIGHT
    return SQUARE_FILL


@dataclass(frozen=True)
class BitmapGlyph:
    name: str
    codepoint: int
    width: int
    height: int
    left: int
    top: int
    paint: object
    probes: tuple

    def pixels(self, scale: int) -> tuple:
        w, h = self.width * scale, self.height * scale
        rows = bytearray()
        for y in range(h):
            for x in range(w):
                rows += bytes(self.paint((x + 0.5) / w, (y + 0.5) / h))
        return w, h, bytes(rows)


BITMAP_GLYPHS = [
    BitmapGlyph("u1F600", 0x1F600, 64, 64, 0, 56, smile, ((16, 16), (47, 16), (32, 47), (2, 2))),
    BitmapGlyph("uni2B50", 0x2B50, 64, 64, 0, 56, star, ((32, 16), (16, 47), (47, 47), (61, 61))),
    BitmapGlyph("uni25A0", 0x25A0, 40, 48, 12, 52, square, ((4, 4), (20, 24), (35, 43))),
]


def png(width: int, height: int, rgba: bytes) -> bytes:
    stride = width * 4
    raw = b"".join(b"\x00" + rgba[y * stride:(y + 1) * stride] for y in range(height))
    stored = bytearray(b"\x78\x01")
    for start in range(0, len(raw), 0xFFFF):
        block = raw[start:start + 0xFFFF]
        stored += bytes([start + 0xFFFF >= len(raw)]) + struct.pack("<HH", len(block), len(block) ^ 0xFFFF) + block
    stored += struct.pack(">I", zlib.adler32(raw))

    def chunk(tag: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", bytes(stored)) + chunk(b"IEND", b"")


def decode_png(data: bytes) -> tuple:
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    at, idat, header = 8, b"", None
    while at < len(data):
        (length,) = struct.unpack(">I", data[at:at + 4])
        tag, body = data[at + 4:at + 8], data[at + 8:at + 8 + length]
        assert zlib.crc32(tag + body) == struct.unpack(">I", data[at + 8 + length:at + 12 + length])[0]
        if tag == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif tag == b"IDAT":
            idat += body
        at += 12 + length
    width, height, depth, colour, *_ = header
    assert (depth, colour) == (8, 6), "expected 8-bit RGBA"
    raw = zlib.decompress(idat)
    stride = width * 4 + 1
    assert all(raw[y * stride] == 0 for y in range(height)), "expected filter 0 rows"
    return width, height, b"".join(raw[y * stride + 1:(y + 1) * stride] for y in range(height))


def bitmap_font(family: str) -> FontBuilder:
    names = [".notdef", "space"] + [g.name for g in BITMAP_GLYPHS]
    fb = FontBuilder(BITMAP_UPM, isTTF=True)
    fb.updateHead(created=BITMAP_TIMESTAMP, modified=BITMAP_TIMESTAMP)
    fb.setupGlyphOrder(names)
    fb.setupCharacterMap({0x20: "space"} | {g.codepoint: g.name for g in BITMAP_GLYPHS})
    fb.setupGlyf({n: TTGlyphPen(None).glyph() for n in names})
    em = BITMAP_UPM // BITMAP_PPEM
    fb.setupHorizontalMetrics({".notdef": (512, 0), "space": (512, 0)} | {g.name: (64 * em, 0) for g in BITMAP_GLYPHS})
    fb.setupHorizontalHeader(ascent=56 * em, descent=-8 * em)
    ps = family.replace(" ", "")
    fb.setupNameTable(
        {
            "copyright": "Generated by scripts/build-text-test-fonts.py from code alone; no third-party data.",
            "familyName": family,
            "styleName": "Regular",
            "uniqueFontIdentifier": f"{ps}-Regular 1.000",
            "fullName": f"{family} Regular",
            "version": "Version 1.000",
            "psName": f"{ps}-Regular",
        },
        mac=False,
    )
    fb.setupOS2(
        sTypoAscender=56 * em, sTypoDescender=-8 * em, sTypoLineGap=0,
        usWinAscent=56 * em, usWinDescent=8 * em, achVendID="NONE", fsType=0,
    )
    fb.setupPost()
    return fb


def save(fb: FontBuilder) -> bytes:
    out = io.BytesIO()
    fb.font.save(out)
    return out.getvalue()


def build_sbix() -> bytes:
    fb = bitmap_font("Test Bitmap Sbix")
    sbix = newTable("sbix")
    for scale in (1, 2):
        strike = SbixStrike(ppem=BITMAP_PPEM * scale, resolution=72)
        for g in BITMAP_GLYPHS:
            w, h, rgba = g.pixels(scale)
            strike.glyphs[g.name] = SbixGlyph(
                glyphName=g.name, graphicType="png ", imageData=png(w, h, rgba),
                originOffsetX=g.left * scale, originOffsetY=(g.top - g.height) * scale,
            )
        sbix.strikes[strike.ppem] = strike
    fb.font["sbix"] = sbix
    return save(fb)


def build_cbdt() -> bytes:
    fb = bitmap_font("Test Bitmap Cbdt")
    strike_data = {}
    for g in BITMAP_GLYPHS:
        w, h, rgba = g.pixels(1)
        bitmap = cbdt_bitmap_format_17(None, None)
        bitmap.metrics = SmallGlyphMetrics()
        for field, value in dict(width=w, height=h, BearingX=g.left, BearingY=g.top, Advance=BITMAP_PPEM).items():
            setattr(bitmap.metrics, field, value)
        bitmap.imageData = png(w, h, rgba)
        strike_data[g.name] = bitmap
    cbdt = newTable("CBDT")
    cbdt.version = 3.0
    cbdt.strikeData = [strike_data]

    strike = Strike()
    size = strike.bitmapSizeTable
    lines = dict(
        ascender=56, descender=-8, widthMax=max(g.width for g in BITMAP_GLYPHS),
        caretSlopeNumerator=0, caretSlopeDenominator=0, caretOffset=0,
        minOriginSB=min(g.left for g in BITMAP_GLYPHS),
        minAdvanceSB=min(BITMAP_PPEM - g.left - g.width for g in BITMAP_GLYPHS),
        maxBeforeBL=max(g.top for g in BITMAP_GLYPHS),
        minAfterBL=min(g.top - g.height for g in BITMAP_GLYPHS), pad1=0, pad2=0,
    )
    for direction in ("hori", "vert"):
        metrics = SbitLineMetrics()
        for field, value in lines.items():
            setattr(metrics, field, value)
        setattr(size, direction, metrics)
    for field, value in dict(colorRef=0, ppemX=BITMAP_PPEM, ppemY=BITMAP_PPEM, bitDepth=32, flags=1).items():
        setattr(size, field, value)
    index = eblc_index_sub_table_1(None, None)
    index.indexFormat, index.imageFormat = 1, 17
    index.names = [g.name for g in BITMAP_GLYPHS]
    strike.indexSubTables = [index]
    cblc = newTable("CBLC")
    cblc.version = 3.0
    cblc.strikes = [strike]
    fb.font["CBDT"], fb.font["CBLC"] = cbdt, cblc
    return save(fb)


def bitmap_images(ttf: TTFont) -> dict:
    """(ppem, glyph name) -> (left, top, png bytes), read back from a saved font."""
    images = {}
    if "sbix" in ttf:
        for ppem, strike in ttf["sbix"].strikes.items():
            for name_, glyph in strike.glyphs.items():
                if glyph.graphicType == "png ":
                    height = struct.unpack(">I", glyph.imageData[20:24])[0]
                    images[ppem, name_] = (glyph.originOffsetX, glyph.originOffsetY + height, glyph.imageData)
    if "CBDT" in ttf:
        for strike, data in zip(ttf["CBLC"].strikes, ttf["CBDT"].strikeData):
            for name_, bitmap in data.items():
                m = bitmap.metrics
                images[strike.bitmapSizeTable.ppemX, name_] = (m.BearingX, m.BearingY, bitmap.imageData)
    return images


def check_bitmap(file: str, data: bytes, scales: tuple, notes: list) -> None:
    ttf = TTFont(io.BytesIO(data))
    cmap = ttf.getBestCmap()
    images = bitmap_images(ttf)
    assert len(images) == len(BITMAP_GLYPHS) * len(scales), f"{file}: {sorted(images)}"
    for g in BITMAP_GLYPHS:
        assert cmap[g.codepoint] == g.name
        for scale in scales:
            left, top, image = images[BITMAP_PPEM * scale, g.name]
            assert (left, top) == (g.left * scale, g.top * scale), f"{file} {g.name}@{scale}: placed at {left},{top}"
            assert decode_png(image) == g.pixels(scale), f"{file} {g.name}@{scale}: pixels differ from the drawing"
    notes.append(f"unitsPerEm {BITMAP_UPM}; hhea/OS/2 ascender 56 px, descender -8 px at ppem {BITMAP_PPEM}; "
                 f"glyph advance 64 px ({64 * BITMAP_UPM // BITMAP_PPEM} units); .notdef and space 512 units")
    notes.append(
        f"strikes: {', '.join(str(BITMAP_PPEM * s) for s in scales)} ppem; PNG 8-bit RGBA, straight alpha "
        "(a premultiplying decoder may return a half-alpha channel one off, e.g. G 159 for 160 at alpha 128)"
    )
    for g in BITMAP_GLYPHS:
        for scale in scales:
            w, h, rgba = g.pixels(scale)
            left, top = g.left * scale, g.top * scale
            placement = (f"sbix originOffsetX {left} originOffsetY {top - h}" if "sbix" in file
                         else f"CBDT BearingX {left} BearingY {top} Advance {BITMAP_PPEM * scale}")
            notes.append(f"{g.name} U+{g.codepoint:04X} at {BITMAP_PPEM * scale} ppem: image {w}x{h} px, "
                         f"left {left}, top {top} ({placement})")
            for x, y in g.probes:
                x, y = x * scale, y * scale
                at = (y * w + x) * 4
                notes.append(f"  pixel ({x}, {y}) = RGBA {tuple(rgba[at:at + 4])}")


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--tarballs", type=Path, help="keep and reuse the npm tarballs in this folder")
    parser.add_argument("--out", type=Path, default=FONTS_DIR, help="output folder (default: tests/fonts)")
    args = parser.parse_args()
    if args.tarballs:
        args.tarballs.mkdir(parents=True, exist_ok=True)

    tarballs = {key: fetch(p, args.tarballs) for key, p in PACKAGES.items()}
    licences = {p.licence_file: read_member(tarballs[k], "package/LICENSE") for k, p in PACKAGES.items()}
    assert read_member(tarballs["inter"], "package/LICENSE") == read_member(tarballs["inter-variable"], "package/LICENSE")

    outputs, sections = {}, []
    for font in SUBSETS:
        package = PACKAGES[font.package]
        source_bytes = read_member(tarballs[font.package], font.member)
        source = TTFont(io.BytesIO(source_bytes))
        data = subset(source_bytes, font)
        notes = []
        check_subset(font, source, data, notes)
        ttf = TTFont(io.BytesIO(data))
        licence = licences[package.licence_file].decode("utf-8")
        reserved = reserved_font_names(licence, source)
        families = [name(ttf, i) for i in (1, 4, 6, 16) if name(ttf, i)]
        clash = [f for f in families for r in reserved if r.lower() in f.lower()]
        assert not clash, f"{font.file}: family name {clash} uses a Reserved Font Name {reserved}"
        if reserved:
            rfn = (f"name ID 0 declares {', '.join(repr(r) for r in reserved)}; no family name uses it, "
                   "so the names are kept")
        else:
            rfn = "none (the LICENSE header and name IDs 0, 13, 14 declare none)"
        outputs[font.file] = data
        sections.append([
            font.file,
            f"source: {package.name}@{package.version}",
            f"tarball: {package.url}",
            f"tarball sha256: {package.sha256}",
            f"file in tarball: {font.member}",
            f"characters ({len(font.chars)}): {codepoints(font.chars)}",
            *([f"test strings: {' / '.join(CJK_STRINGS)}"] if font.chars is CJK else []),
            f"glyphs: {len(ttf.getGlyphOrder())} (source {len(source.getGlyphOrder())})",
            f"tables: {' '.join(sorted(t for t in ttf.keys() if t != 'GlyphOrder'))}",
            f"names: family {name(ttf, 1)!r}, style {name(ttf, 2)!r}, full {name(ttf, 4)!r}, "
            f"PostScript {name(ttf, 6)!r} (kept from the source)",
            f"name ID 13: {'present' if name(ttf, 13) else 'absent'}; name ID 14: {name(ttf, 14)}",
            f"licence: SIL Open Font License 1.1, {package.licence_file} (the package's LICENSE, verbatim)",
            f"reserved font name: {rfn}",
            *notes,
        ])

    for file, build, scales in (("test-bitmap-sbix.ttf", build_sbix, (1, 2)), ("test-bitmap-cbdt.ttf", build_cbdt, (1,))):
        data = build()
        notes = []
        check_bitmap(file, data, scales, notes)
        ttf = TTFont(io.BytesIO(data))
        outputs[file] = data
        sections.append([
            file,
            "source: generated by this script from code alone (no third-party data)",
            f"glyphs: {len(ttf.getGlyphOrder())} ({', '.join(ttf.getGlyphOrder())})",
            f"tables: {' '.join(sorted(t for t in ttf.keys() if t != 'GlyphOrder'))}",
            f"names: family {name(ttf, 1)!r}, style {name(ttf, 2)!r}",
            *notes,
        ])

    args.out.mkdir(parents=True, exist_ok=True)
    for file, data in outputs.items():
        (args.out / file).write_bytes(data)
    for file, data in licences.items():
        (args.out / file).write_bytes(data)

    lines = [
        "Fonts for crates/editor-text's tests, built by scripts/build-text-test-fonts.py",
        f"(python3 -I, fontTools {FONTTOOLS_VERSION}). Run it again to rebuild them; it fails unless every",
        "font hashes to the sha256 below. Plain TrueType, no WOFF, no build timestamp.",
        "",
    ]
    for section, (file, data) in zip(sections, outputs.items()):
        lines += [section[0], f"  size: {len(data)} bytes", f"  sha256: {sha256(data)}"]
        lines += [f"  {line}" for line in section[1:]] + [""]
    lines.append(f"total: {sum(len(d) for d in outputs.values())} bytes of fonts")
    (args.out / "SOURCES.txt").write_bytes(("\n".join(lines) + "\n").encode("utf-8"))

    drift = {f: sha256(d) for f, d in outputs.items() if sha256(d) != OUTPUT_SHA256.get(f)}
    for file, data in outputs.items():
        print(f"{len(data):>8}  {sha256(data)}  {file}")
    if drift:
        print("\nOutputs differ from OUTPUT_SHA256; if the change is intended, paste:", file=sys.stderr)
        print("OUTPUT_SHA256 = {", file=sys.stderr)
        for file, data in outputs.items():
            print(f'    "{file}": "{sha256(data)}",', file=sys.stderr)
        print("}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
