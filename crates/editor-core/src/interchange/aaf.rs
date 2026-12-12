//! In-tree pure-Rust Audio-Stem AAF (`.aaf`) reader and writer over Microsoft Compound File Binary
//! (MS-CFB / OLE2 Structured Storage, SMPTE ST 2001).
//!
//! Zero external GPL dependencies (`LibAAF` excluded), zero `unsafe`, zero panics on malformed or
//! truncated binaries, and bounded allocations for fuzzing safety.
//!
//! Supports the Pro Tools / Logic / Reaper audio-stem round-trip subset:
//! `Header`, `ContentStorage`, `CompositionMob`, `MasterMob`, `SourceMob`, `TimelineMobSlot`,
//! `EventMobSlot` (markers), `Sequence`, `Filler`, `SourceClip`, `OperationGroup` (clip gain via
//! `ConstantValue` and linear fades via `VaryingValue` + `ControlPoint`), `Transition`,
//! `WAVEPCMDescriptor`, and `NetworkLocator`.

use std::collections::{HashMap, HashSet};

use crate::audio::db_to_gain;
use crate::project::types::{Content, Project};
use crate::time::{Rate, to_rate};
use crate::transitions::portions;

use super::{
    DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_SAMPLE_RATE, DEFAULT_WIDTH, ImportedProject,
    InterchangeError, InterchangeFormat, InterchangeOptions, InterchangeResult, InterchangeWarning,
    ProjectBuilder, TimelineMarker, basename_of, clamp_speed_with_warning, file_url_to_path,
    gain_to_db, partition_project_tracks, path_to_file_url, rate_to_f64, rational_to_frames,
    sanitize_fps, warn_unrepresented_project_features,
};

// ---------------------------------------------------------------------------
// Constants & SMPTE / AAF Class CLSIDs and PIDs
// ---------------------------------------------------------------------------

const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const NOSTREAM: u32 = 0xFFFF_FFFF;
const FREESECT: u32 = 0xFFFF_FFFF;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const FATSECT: u32 = 0xFFFF_FFFD;
const DIFSECT: u32 = 0xFFFF_FFFC;
const MAXREGSECT: u32 = 0xFFFF_FFFA;

const MINI_CUTOFF: usize = 4096;
const MINI_SECTOR_SIZE: usize = 64;
const V3_SECTOR_SIZE: usize = 512;

const MAX_DIR_ENTRIES: usize = 65_536;
const MAX_STREAM_BYTES: usize = 32 * 1024 * 1024;
const MAX_TRAVERSAL_DEPTH: usize = 32;
const MAX_AAF_VISITED_OBJECTS: usize = 65_536;
const MAX_AAF_CLIPS: usize = 32_768;

// AAF Structured Storage v1.1 root CLSID (512-byte sectors): 42464141-000d-4d4f-060e-2b34010101ff
const CLSID_AAF_ROOT: [u8; 16] = [
    0x41, 0x41, 0x46, 0x42, 0x0D, 0x00, 0x4F, 0x4D, 0x06, 0x0E, 0x2B, 0x34, 0x01, 0x01, 0x01, 0xFF,
];
// Standard AAF object class AUIDs (stored in little-endian mixed GUID order in CFB directory CLSID)
const CLSID_HEADER: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x2F, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_CONTENT_STORAGE: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x18, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_COMPOSITION_MOB: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x36, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_MASTER_MOB: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x37, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_SOURCE_MOB: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x38, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_TIMELINE_MOB_SLOT: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x3B, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_EVENT_MOB_SLOT: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x39, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_SEQUENCE: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x0F, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_FILLER: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x09, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_SOURCE_CLIP: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x11, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_OPERATION_GROUP: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x0A, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_TRANSITION: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x17, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_CONSTANT_VALUE: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x3D, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_VARYING_VALUE: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x3E, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_CONTROL_POINT: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x19, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_WAVE_PCM_DESCRIPTOR: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x48, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_NETWORK_LOCATOR: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x32, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];
const CLSID_COMMENT_MARKER: [u8; 16] = [
    0x01, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x08, 0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01,
];

// AAF DataDefinition / Operation / Parameter AUIDs
const AUID_DATA_SOUND: [u8; 16] = [
    0x02, 0x02, 0x03, 0x01, 0x00, 0x02, 0x00, 0x00, 0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x01,
];
const AUID_OP_MONO_AUDIO_GAIN: [u8; 16] = [
    0x90, 0xA8, 0x2E, 0x9D, 0x68, 0x09, 0xD3, 0x11, 0x8A, 0x38, 0x00, 0x50, 0x04, 0x0E, 0xF7, 0xD2,
];
const AUID_OP_AUDIO_DISSOLVE: [u8; 16] = [
    0x91, 0xA8, 0x2E, 0x9D, 0x68, 0x09, 0xD3, 0x11, 0x8A, 0x38, 0x00, 0x50, 0x04, 0x0E, 0xF7, 0xD2,
];
const AUID_OP_AUDIO_SPEED: [u8; 16] = [
    0x92, 0xA8, 0x2E, 0x9D, 0x68, 0x09, 0xD3, 0x11, 0x8A, 0x38, 0x00, 0x50, 0x04, 0x0E, 0xF7, 0xD2,
];
const AUID_PARAM_AMPLITUDE: [u8; 16] = [
    0xA0, 0xA8, 0x2E, 0x9D, 0x68, 0x09, 0xD3, 0x11, 0x8A, 0x38, 0x00, 0x50, 0x04, 0x0E, 0xF7, 0xD2,
];
const AUID_PARAM_SPEED_RATIO: [u8; 16] = [
    0xA1, 0xA8, 0x2E, 0x9D, 0x68, 0x09, 0xD3, 0x11, 0x8A, 0x38, 0x00, 0x50, 0x04, 0x0E, 0xF7, 0xD2,
];
const AUID_INTERP_LINEAR: [u8; 16] = [
    0x51, 0xD2, 0xB8, 0x5B, 0x00, 0x00, 0x00, 0x00, 0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x01,
];

// AAF Stored Forms
const SF_DATA: u16 = 0x0082;
const SF_STRONG_REF: u16 = 0x0022;
const SF_STRONG_REF_VECTOR: u16 = 0x0032;
const SF_STRONG_REF_SET: u16 = 0x003A;

// AAF Standard Property IDs (PIDs)
const PID_DATA_DEF: u16 = 0x0201;
const PID_LENGTH: u16 = 0x0202;
const PID_EVENT_POSITION: u16 = 0x0601;
const PID_EVENT_COMMENT: u16 = 0x0602;
const PID_OP_OPERATION: u16 = 0x0B01;
const PID_OP_INPUT_SEGMENTS: u16 = 0x0B02;
const PID_OP_PARAMETERS: u16 = 0x0B03;
const PID_SEQ_COMPONENTS: u16 = 0x1001;
const PID_SRC_ID: u16 = 0x1101;
const PID_SRC_SLOT_ID: u16 = 0x1102;
const PID_SRC_START_TIME: u16 = 0x1201;
const PID_TR_CUT_POINT: u16 = 0x1701;
const PID_TR_OP_GROUP: u16 = 0x1702;
const PID_CONTENT_MOBS: u16 = 0x1901;
const PID_ESSENCE_LOCATOR: u16 = 0x2F01;
const PID_FILE_SAMPLE_RATE: u16 = 0x3001;
const PID_FILE_LENGTH: u16 = 0x3002;
const PID_HDR_BYTE_ORDER: u16 = 0x3B01;
const PID_HDR_CONTENT: u16 = 0x3B03;
const PID_HDR_VERSION: u16 = 0x3B05;
const PID_SOUND_QUANT_BITS: u16 = 0x3D01;
const PID_SOUND_SAMPLE_RATE: u16 = 0x3D03;
const PID_SOUND_CHANNELS: u16 = 0x3D07;
const PID_NET_LOCATOR_URL: u16 = 0x4001;
const PID_MOB_ID: u16 = 0x4401;
const PID_MOB_NAME: u16 = 0x4402;
const PID_MOB_SLOTS: u16 = 0x4403;
const PID_SRC_MOB_DESC: u16 = 0x4701;
const PID_SLOT_ID: u16 = 0x4801;
const PID_SLOT_NAME: u16 = 0x4802;
const PID_SLOT_SEGMENT: u16 = 0x4803;
const PID_SLOT_PHYS_TRACK: u16 = 0x4804;
const PID_SLOT_EDIT_RATE: u16 = 0x4B01;
const PID_SLOT_ORIGIN: u16 = 0x4B02;
const PID_PARAM_DEF: u16 = 0x4C01;
const PID_CONST_VALUE: u16 = 0x4D01;
const PID_VARYING_INTERP: u16 = 0x4E01;
const PID_VARYING_POINTS: u16 = 0x4E02;
const PID_CP_TIME: u16 = 0x5001;
const PID_CP_VALUE: u16 = 0x5002;

// ---------------------------------------------------------------------------
// Pure-Rust MS-CFB (OLE2) In-Memory Tree & Binary Writer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum CfbEntryKind {
    Storage {
        clsid: [u8; 16],
        children: Vec<CfbNode>,
    },
    Stream {
        data: Vec<u8>,
    },
}

#[derive(Clone, Debug)]
struct CfbNode {
    name: String,
    kind: CfbEntryKind,
}

impl CfbNode {
    fn storage(name: impl Into<String>, clsid: [u8; 16]) -> Self {
        Self {
            name: name.into(),
            kind: CfbEntryKind::Storage {
                clsid,
                children: Vec::new(),
            },
        }
    }

    fn stream(name: impl Into<String>, data: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            kind: CfbEntryKind::Stream { data },
        }
    }

    fn add_child(&mut self, child: CfbNode) {
        if let CfbEntryKind::Storage { children, .. } = &mut self.kind {
            children.push(child);
        }
    }
}

/// MS-CFB directory entry ordering: shorter UTF-16 name first, then case-insensitive UTF-16 code unit order.
fn cfb_name_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let ua: Vec<u16> = a.encode_utf16().collect();
    let ub: Vec<u16> = b.encode_utf16().collect();
    ua.len().cmp(&ub.len()).then_with(|| {
        let ia = ua.iter().map(|&c| {
            if (b'a' as u16..=b'z' as u16).contains(&c) {
                c - 32
            } else {
                c
            }
        });
        let ib = ub.iter().map(|&c| {
            if (b'a' as u16..=b'z' as u16).contains(&c) {
                c - 32
            } else {
                c
            }
        });
        ia.cmp(ib)
    })
}

struct FlatDirEntry {
    name: String,
    obj_type: u8,
    color: u8,
    left: u32,
    right: u32,
    child: u32,
    clsid: [u8; 16],
    start_sector: u32,
    stream_size: u64,
}

fn write_cfb(root: &CfbNode) -> Result<Vec<u8>, InterchangeError> {
    let mut entries: Vec<FlatDirEntry> = Vec::new();
    let mut mini_stream: Vec<u8> = Vec::new();
    let mut mini_fat: Vec<u32> = Vec::new();
    let mut reg_sectors: Vec<[u8; V3_SECTOR_SIZE]> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();

    let alloc_reg_stream =
        |data: &[u8], reg_sectors: &mut Vec<[u8; V3_SECTOR_SIZE]>, fat: &mut Vec<u32>| -> u32 {
            if data.is_empty() {
                return ENDOFCHAIN;
            }
            let first = reg_sectors.len() as u32;
            let chunks = data.chunks(V3_SECTOR_SIZE);
            let count = chunks.len();
            for (i, chunk) in chunks.enumerate() {
                let mut sec = [0u8; V3_SECTOR_SIZE];
                sec[..chunk.len()].copy_from_slice(chunk);
                reg_sectors.push(sec);
                let next = if i + 1 < count {
                    first + (i as u32) + 1
                } else {
                    ENDOFCHAIN
                };
                fat.push(next);
            }
            first
        };

    let alloc_mini_stream =
        |data: &[u8], mini_stream: &mut Vec<u8>, mini_fat: &mut Vec<u32>| -> u32 {
            if data.is_empty() {
                return ENDOFCHAIN;
            }
            let first = mini_fat.len() as u32;
            let chunks = data.chunks(MINI_SECTOR_SIZE);
            let count = chunks.len();
            for (i, chunk) in chunks.enumerate() {
                mini_stream.extend_from_slice(chunk);
                if chunk.len() < MINI_SECTOR_SIZE {
                    mini_stream.resize(mini_stream.len() + (MINI_SECTOR_SIZE - chunk.len()), 0);
                }
                let next = if i + 1 < count {
                    first + (i as u32) + 1
                } else {
                    ENDOFCHAIN
                };
                mini_fat.push(next);
            }
            first
        };

    // Build flattened directory entries recursively (bounded depth <= 16 for our AAF tree).
    #[allow(clippy::too_many_arguments)]
    fn flatten(
        node: &CfbNode,
        is_root: bool,
        entries: &mut Vec<FlatDirEntry>,
        mini_stream: &mut Vec<u8>,
        mini_fat: &mut Vec<u32>,
        reg_sectors: &mut Vec<[u8; V3_SECTOR_SIZE]>,
        fat: &mut Vec<u32>,
        alloc_reg: &impl Fn(&[u8], &mut Vec<[u8; V3_SECTOR_SIZE]>, &mut Vec<u32>) -> u32,
        alloc_mini: &impl Fn(&[u8], &mut Vec<u8>, &mut Vec<u32>) -> u32,
    ) -> u32 {
        let my_id = entries.len() as u32;
        match &node.kind {
            CfbEntryKind::Stream { data } => {
                let start = if data.len() < MINI_CUTOFF {
                    alloc_mini(data, mini_stream, mini_fat)
                } else {
                    alloc_reg(data, reg_sectors, fat)
                };
                entries.push(FlatDirEntry {
                    name: node.name.clone(),
                    obj_type: 2,
                    color: 1,
                    left: NOSTREAM,
                    right: NOSTREAM,
                    child: NOSTREAM,
                    clsid: [0u8; 16],
                    start_sector: start,
                    stream_size: data.len() as u64,
                });
                my_id
            }
            CfbEntryKind::Storage { clsid, children } => {
                entries.push(FlatDirEntry {
                    name: if is_root {
                        "Root Entry".to_owned()
                    } else {
                        node.name.clone()
                    },
                    obj_type: if is_root { 5 } else { 1 },
                    color: 1,
                    left: NOSTREAM,
                    right: NOSTREAM,
                    child: NOSTREAM,
                    clsid: *clsid,
                    start_sector: ENDOFCHAIN,
                    stream_size: 0,
                });
                let mut sorted_children: Vec<&CfbNode> = children.iter().collect();
                sorted_children.sort_by(|a, b| cfb_name_cmp(&a.name, &b.name));
                let child_ids: Vec<u32> = sorted_children
                    .iter()
                    .map(|c| {
                        flatten(
                            c,
                            false,
                            entries,
                            mini_stream,
                            mini_fat,
                            reg_sectors,
                            fat,
                            alloc_reg,
                            alloc_mini,
                        )
                    })
                    .collect();

                fn build_bst(ids: &[u32], entries: &mut [FlatDirEntry], depth: usize) -> u32 {
                    if ids.is_empty() {
                        return NOSTREAM;
                    }
                    let mid = ids.len() / 2;
                    let root_id = ids[mid];
                    let left_id = build_bst(&ids[..mid], entries, depth + 1);
                    let right_id = build_bst(&ids[mid + 1..], entries, depth + 1);
                    if let Some(e) = entries.get_mut(root_id as usize) {
                        e.left = left_id;
                        e.right = right_id;
                        // All-black balanced tree is valid for MS-CFB red-black invariants when black-height is uniform;
                        // color single leaf level red if depth is odd when needed, or keep black for complete balance.
                        e.color = if depth % 2 == 1 && left_id == NOSTREAM && right_id == NOSTREAM {
                            0
                        } else {
                            1
                        };
                    }
                    root_id
                }

                let child_root = build_bst(&child_ids, entries, 0);
                if let Some(e) = entries.get_mut(my_id as usize) {
                    e.child = child_root;
                }
                my_id
            }
        }
    }

    flatten(
        root,
        true,
        &mut entries,
        &mut mini_stream,
        &mut mini_fat,
        &mut reg_sectors,
        &mut fat,
        &alloc_reg_stream,
        &alloc_mini_stream,
    );

    // 1. Place the Mini-Stream container into regular sectors and point Root Entry at it.
    let mini_stream_start = if mini_stream.is_empty() {
        ENDOFCHAIN
    } else {
        alloc_reg_stream(&mini_stream, &mut reg_sectors, &mut fat)
    };
    if let Some(root_entry) = entries.get_mut(0) {
        root_entry.start_sector = mini_stream_start;
        root_entry.stream_size = mini_stream.len() as u64;
    }

    // 2. Place Mini-FAT sectors into regular sectors.
    let (first_mini_fat, num_mini_fat) = if mini_fat.is_empty() {
        (ENDOFCHAIN, 0u32)
    } else {
        let mut mf_bytes = Vec::with_capacity(mini_fat.len() * 4);
        for &val in &mini_fat {
            mf_bytes.extend_from_slice(&val.to_le_bytes());
        }
        // Pad last mini-FAT sector with FREESECT
        let rem = mf_bytes.len() % V3_SECTOR_SIZE;
        if rem != 0 {
            let pad_entries = (V3_SECTOR_SIZE - rem) / 4;
            for _ in 0..pad_entries {
                mf_bytes.extend_from_slice(&FREESECT.to_le_bytes());
            }
        }
        let n_secs = (mf_bytes.len() / V3_SECTOR_SIZE) as u32;
        let first = alloc_reg_stream(&mf_bytes, &mut reg_sectors, &mut fat);
        (first, n_secs)
    };

    // 3. Serialize Directory Entries into 512-byte sectors (4 entries per sector).
    let dir_bytes_len = entries.len().div_ceil(4) * V3_SECTOR_SIZE;
    let mut dir_bytes = vec![0u8; dir_bytes_len];
    for (idx, e) in entries.iter().enumerate() {
        let base = idx * 128;
        let utf16: Vec<u16> = e.name.encode_utf16().take(31).collect();
        for (j, &cu) in utf16.iter().enumerate() {
            let off = base + j * 2;
            dir_bytes[off..off + 2].copy_from_slice(&cu.to_le_bytes());
        }
        let name_byte_len = ((utf16.len() + 1) * 2) as u16;
        dir_bytes[base + 64..base + 66].copy_from_slice(&name_byte_len.to_le_bytes());
        dir_bytes[base + 66] = e.obj_type;
        dir_bytes[base + 67] = e.color;
        dir_bytes[base + 68..base + 72].copy_from_slice(&e.left.to_le_bytes());
        dir_bytes[base + 72..base + 76].copy_from_slice(&e.right.to_le_bytes());
        dir_bytes[base + 76..base + 80].copy_from_slice(&e.child.to_le_bytes());
        dir_bytes[base + 80..base + 96].copy_from_slice(&e.clsid);
        dir_bytes[base + 116..base + 120].copy_from_slice(&e.start_sector.to_le_bytes());
        dir_bytes[base + 120..base + 128].copy_from_slice(&e.stream_size.to_le_bytes());
    }
    let first_dir_sector = alloc_reg_stream(&dir_bytes, &mut reg_sectors, &mut fat);

    // 4. Allocate FAT and DIFAT sectors until fixed point.
    let entries_per_fat = V3_SECTOR_SIZE / 4; // 128
    let entries_per_difat = entries_per_fat - 1; // 127 (+ next pointer)
    let mut num_fat_sectors = fat.len().div_ceil(entries_per_fat).max(1);
    let mut num_difat_sectors = if num_fat_sectors > 109 {
        (num_fat_sectors - 109).div_ceil(entries_per_difat)
    } else {
        0
    };
    loop {
        let total_entries = fat.len() + num_fat_sectors + num_difat_sectors;
        let needed_fat = total_entries.div_ceil(entries_per_fat).max(1);
        let needed_difat = if needed_fat > 109 {
            (needed_fat - 109).div_ceil(entries_per_difat)
        } else {
            0
        };
        if needed_fat == num_fat_sectors && needed_difat == num_difat_sectors {
            break;
        }
        num_fat_sectors = needed_fat;
        num_difat_sectors = needed_difat;
    }

    let mut fat_sector_ids: Vec<u32> = Vec::with_capacity(num_fat_sectors);
    for _ in 0..num_fat_sectors {
        let sec_id = fat.len() as u32;
        fat.push(FATSECT);
        fat_sector_ids.push(sec_id);
        reg_sectors.push([0u8; V3_SECTOR_SIZE]);
    }
    let mut difat_sector_ids: Vec<u32> = Vec::with_capacity(num_difat_sectors);
    for _ in 0..num_difat_sectors {
        let sec_id = fat.len() as u32;
        fat.push(DIFSECT);
        difat_sector_ids.push(sec_id);
        reg_sectors.push([0u8; V3_SECTOR_SIZE]);
    }

    // Write FAT sector contents
    for (fi, &sec_id) in fat_sector_ids.iter().enumerate() {
        let mut buf = [0u8; V3_SECTOR_SIZE];
        for slot in 0..entries_per_fat {
            let fat_idx = fi * entries_per_fat + slot;
            let val = fat.get(fat_idx).copied().unwrap_or(FREESECT);
            let off = slot * 4;
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        if let Some(target) = reg_sectors.get_mut(sec_id as usize) {
            *target = buf;
        }
    }

    // Write DIFAT sector contents (if > 109 FAT sectors)
    for (di, &sec_id) in difat_sector_ids.iter().enumerate() {
        let mut buf = [0u8; V3_SECTOR_SIZE];
        for slot in 0..entries_per_difat {
            let fat_list_idx = 109 + di * entries_per_difat + slot;
            let val = fat_sector_ids
                .get(fat_list_idx)
                .copied()
                .unwrap_or(FREESECT);
            let off = slot * 4;
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        let next_difat = difat_sector_ids.get(di + 1).copied().unwrap_or(ENDOFCHAIN);
        buf[V3_SECTOR_SIZE - 4..V3_SECTOR_SIZE].copy_from_slice(&next_difat.to_le_bytes());
        if let Some(target) = reg_sectors.get_mut(sec_id as usize) {
            *target = buf;
        }
    }

    // 5. Build 512-byte MS-CFB v3 Header
    let mut header = [0u8; V3_SECTOR_SIZE];
    header[0..8].copy_from_slice(&CFB_MAGIC);
    header[24..26].copy_from_slice(&0x003Eu16.to_le_bytes()); // Minor version 3.62
    header[26..28].copy_from_slice(&0x0003u16.to_le_bytes()); // Major version 3
    header[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes()); // Byte order LE
    header[30..32].copy_from_slice(&0x0009u16.to_le_bytes()); // Sector shift 9 (512B)
    header[32..34].copy_from_slice(&0x0006u16.to_le_bytes()); // Mini sector shift 6 (64B)
    header[44..48].copy_from_slice(&(num_fat_sectors as u32).to_le_bytes());
    header[48..52].copy_from_slice(&first_dir_sector.to_le_bytes());
    header[56..60].copy_from_slice(&(MINI_CUTOFF as u32).to_le_bytes());
    header[60..64].copy_from_slice(&first_mini_fat.to_le_bytes());
    header[64..68].copy_from_slice(&num_mini_fat.to_le_bytes());
    let first_difat = difat_sector_ids.first().copied().unwrap_or(ENDOFCHAIN);
    header[68..72].copy_from_slice(&first_difat.to_le_bytes());
    header[72..76].copy_from_slice(&(num_difat_sectors as u32).to_le_bytes());
    for slot in 0..109 {
        let val = fat_sector_ids.get(slot).copied().unwrap_or(FREESECT);
        let off = 76 + slot * 4;
        header[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    // 6. Concatenate header + sectors
    let total_bytes = V3_SECTOR_SIZE
        .checked_mul(reg_sectors.len() + 1)
        .ok_or_else(|| InterchangeError::new(InterchangeFormat::Aaf, "CFB size overflow"))?;
    let mut out = Vec::with_capacity(total_bytes);
    out.extend_from_slice(&header);
    for sec in &reg_sectors {
        out.extend_from_slice(sec);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Pure-Rust MS-CFB (v3 & v4) Bounds-Checked Reader
// ---------------------------------------------------------------------------

struct CfbReader<'a> {
    data: &'a [u8],
    sector_size: usize,
    mini_cutoff: usize,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    entries: Vec<ReadDirEntry>,
}

#[derive(Clone, Debug)]
struct ReadDirEntry {
    name: String,
    obj_type: u8,
    left: u32,
    right: u32,
    child: u32,
    clsid: [u8; 16],
    start_sector: u32,
    stream_size: u64,
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    let slice = bytes.get(off..off + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn read_sector(data: &[u8], sector_size: usize, sec_id: u32) -> Option<&[u8]> {
    let idx = (sec_id as usize).checked_add(1)?;
    let start = idx.checked_mul(sector_size)?;
    let end = start.checked_add(sector_size)?;
    data.get(start..end)
}

impl<'a> CfbReader<'a> {
    fn open(data: &'a [u8]) -> Result<Self, InterchangeError> {
        let err = |msg: &str| InterchangeError::new(InterchangeFormat::Aaf, msg);
        if data.len() < V3_SECTOR_SIZE {
            return Err(err("truncated AAF/CFB file (shorter than 512-byte header)"));
        }
        if data[0..8] != CFB_MAGIC {
            return Err(err(
                "invalid AAF/CFB magic header (expected OLE2 signature)",
            ));
        }
        let major_ver = read_u16_le(data, 26).ok_or_else(|| err("missing CFB version"))?;
        let byte_order = read_u16_le(data, 28).ok_or_else(|| err("missing CFB byte order"))?;
        if byte_order != 0xFFFE {
            return Err(err("invalid CFB byte order marker"));
        }
        let sector_shift = read_u16_le(data, 30).ok_or_else(|| err("missing sector shift"))?;
        let mini_shift = read_u16_le(data, 32).ok_or_else(|| err("missing mini sector shift"))?;
        let sector_size = match (major_ver, sector_shift) {
            (3, 9) => 512usize,
            (4, 12) => 4096usize,
            _ => {
                return Err(err("unsupported CFB major version or sector shift"));
            }
        };
        if mini_shift != 6 {
            return Err(err("unsupported CFB mini-sector shift (expected 6)"));
        }
        if data.len() < sector_size {
            return Err(err("CFB file smaller than declared sector size"));
        }

        let max_file_sectors = (data.len() / sector_size).saturating_sub(1);
        let num_fat_sectors = read_u32_le(data, 44).unwrap_or(0) as usize;
        let first_dir_sector = read_u32_le(data, 48).unwrap_or(ENDOFCHAIN);
        let mini_cutoff = read_u32_le(data, 56).unwrap_or(MINI_CUTOFF as u32) as usize;
        let first_mini_fat = read_u32_le(data, 60).unwrap_or(ENDOFCHAIN);
        let num_mini_fat = read_u32_le(data, 64).unwrap_or(0) as usize;
        let first_difat = read_u32_le(data, 68).unwrap_or(ENDOFCHAIN);
        let num_difat = read_u32_le(data, 72).unwrap_or(0) as usize;

        if num_fat_sectors == 0 || num_fat_sectors > max_file_sectors {
            return Err(err("invalid CFB FAT sector count"));
        }
        if num_difat > max_file_sectors {
            return Err(err("invalid CFB DIFAT sector count"));
        }
        if num_mini_fat > max_file_sectors {
            return Err(err("invalid CFB Mini-FAT sector count"));
        }

        // Collect FAT sector IDs from header DIFAT + chained DIFAT sectors.
        let mut fat_sector_ids: Vec<u32> = Vec::with_capacity(num_fat_sectors.min(4096));
        for slot in 0..109 {
            if fat_sector_ids.len() >= num_fat_sectors {
                break;
            }
            let sid = read_u32_le(data, 76 + slot * 4).unwrap_or(FREESECT);
            if sid <= MAXREGSECT {
                fat_sector_ids.push(sid);
            }
        }
        let mut difat_cur = first_difat;
        let mut visited_difat: HashSet<u32> = HashSet::new();
        let entries_per_difat = (sector_size / 4).saturating_sub(1);
        for _ in 0..num_difat {
            if difat_cur > MAXREGSECT || !visited_difat.insert(difat_cur) {
                break;
            }
            let Some(sec) = read_sector(data, sector_size, difat_cur) else {
                return Err(err("DIFAT sector out of file bounds"));
            };
            for slot in 0..entries_per_difat {
                if fat_sector_ids.len() >= num_fat_sectors {
                    break;
                }
                let sid = read_u32_le(sec, slot * 4).unwrap_or(FREESECT);
                if sid <= MAXREGSECT {
                    fat_sector_ids.push(sid);
                }
            }
            difat_cur = read_u32_le(sec, entries_per_difat * 4).unwrap_or(ENDOFCHAIN);
        }

        // Read FAT table
        let entries_per_fat = sector_size / 4;
        let total_fat_entries = fat_sector_ids
            .len()
            .checked_mul(entries_per_fat)
            .filter(|&n| n <= max_file_sectors.saturating_add(entries_per_fat) && n <= 1_048_576)
            .ok_or_else(|| err("CFB FAT size exceeds bounds"))?;
        let mut fat: Vec<u32> = Vec::with_capacity(total_fat_entries);
        for &sid in &fat_sector_ids {
            let Some(sec) = read_sector(data, sector_size, sid) else {
                return Err(err("FAT sector index out of file bounds"));
            };
            for slot in 0..entries_per_fat {
                fat.push(read_u32_le(sec, slot * 4).unwrap_or(FREESECT));
            }
        }

        let read_chain = |start: u32, max_bytes: usize| -> Result<Vec<u8>, InterchangeError> {
            let mut out = Vec::new();
            let mut cur = start;
            let mut seen: HashSet<u32> = HashSet::new();
            while cur <= MAXREGSECT {
                if !seen.insert(cur) {
                    return Err(err("cycle detected in CFB FAT sector chain"));
                }
                if out.len().saturating_add(sector_size) > max_bytes {
                    return Err(err("CFB stream exceeds maximum allowed size"));
                }
                let Some(sec) = read_sector(data, sector_size, cur) else {
                    return Err(err("CFB chain references sector out of file bounds"));
                };
                out.extend_from_slice(sec);
                cur = fat.get(cur as usize).copied().unwrap_or(ENDOFCHAIN);
            }
            Ok(out)
        };

        // Read Directory Stream
        let dir_bytes = read_chain(first_dir_sector, MAX_DIR_ENTRIES * 128)?;
        if dir_bytes.len() < 128 {
            return Err(err("CFB directory stream is empty"));
        }
        let dir_count = (dir_bytes.len() / 128).min(MAX_DIR_ENTRIES);
        let mut entries = Vec::with_capacity(dir_count);
        for idx in 0..dir_count {
            let base = idx * 128;
            let name_len_bytes = read_u16_le(&dir_bytes, base + 64).unwrap_or(0) as usize;
            let code_units = (name_len_bytes.min(64) / 2).saturating_sub(1);
            let mut u16s = Vec::with_capacity(code_units);
            for j in 0..code_units {
                if let Some(cu) = read_u16_le(&dir_bytes, base + j * 2) {
                    if cu == 0 {
                        break;
                    }
                    u16s.push(cu);
                }
            }
            let name = String::from_utf16_lossy(&u16s);
            let obj_type = dir_bytes[base + 66];
            let left = read_u32_le(&dir_bytes, base + 68).unwrap_or(NOSTREAM);
            let right = read_u32_le(&dir_bytes, base + 72).unwrap_or(NOSTREAM);
            let child = read_u32_le(&dir_bytes, base + 76).unwrap_or(NOSTREAM);
            let mut clsid = [0u8; 16];
            clsid.copy_from_slice(&dir_bytes[base + 80..base + 96]);
            let start_sector = read_u32_le(&dir_bytes, base + 116).unwrap_or(ENDOFCHAIN);
            let raw_size = read_u64_le(&dir_bytes, base + 120).unwrap_or(0);
            let stream_size = if major_ver == 3 {
                raw_size & 0xFFFF_FFFF
            } else {
                raw_size
            };
            entries.push(ReadDirEntry {
                name,
                obj_type,
                left,
                right,
                child,
                clsid,
                start_sector,
                stream_size,
            });
        }

        // Read Mini-FAT & Root Mini-Stream
        let mut mini_fat = Vec::new();
        if first_mini_fat <= MAXREGSECT && num_mini_fat > 0 {
            let mf_bytes = read_chain(first_mini_fat, MAX_STREAM_BYTES)?;
            let count = mf_bytes.len() / 4;
            mini_fat.reserve(count);
            for i in 0..count {
                mini_fat.push(read_u32_le(&mf_bytes, i * 4).unwrap_or(FREESECT));
            }
        }
        let mini_stream = if let Some(root_e) = entries.first()
            && root_e.start_sector <= MAXREGSECT
            && root_e.stream_size > 0
        {
            let mut ms = read_chain(root_e.start_sector, MAX_STREAM_BYTES)?;
            let cap = (root_e.stream_size as usize).min(ms.len());
            ms.truncate(cap);
            ms
        } else {
            Vec::new()
        };

        Ok(Self {
            data,
            sector_size,
            mini_cutoff,
            fat,
            mini_fat,
            mini_stream,
            entries,
        })
    }

    fn children_of(&self, storage_id: u32) -> HashMap<String, u32> {
        let mut out = HashMap::new();
        let Some(entry) = self.entries.get(storage_id as usize) else {
            return out;
        };
        if entry.child == NOSTREAM {
            return out;
        }
        let mut stack = vec![entry.child];
        let mut seen = HashSet::new();
        while let Some(id) = stack.pop() {
            if id == NOSTREAM || !seen.insert(id) {
                continue;
            }
            let Some(node) = self.entries.get(id as usize) else {
                continue;
            };
            if node.obj_type == 1 || node.obj_type == 2 {
                out.insert(node.name.to_ascii_lowercase(), id);
            }
            if node.left != NOSTREAM {
                stack.push(node.left);
            }
            if node.right != NOSTREAM {
                stack.push(node.right);
            }
        }
        out
    }

    fn read_stream(&self, entry_id: u32) -> Result<Vec<u8>, InterchangeError> {
        let err = |msg: &str| InterchangeError::new(InterchangeFormat::Aaf, msg);
        let entry = self
            .entries
            .get(entry_id as usize)
            .ok_or_else(|| err("CFB stream id out of range"))?;
        if entry.obj_type != 2 {
            return Err(err("CFB entry is not a stream"));
        }
        let size = entry.stream_size as usize;
        if size > MAX_STREAM_BYTES {
            return Err(err("CFB stream exceeds maximum allowed size"));
        }
        if size == 0 {
            return Ok(Vec::new());
        }
        if size < self.mini_cutoff {
            let mut out = Vec::with_capacity(size.min(self.mini_stream.len()));
            let mut cur = entry.start_sector;
            let mut seen = HashSet::new();
            while cur <= MAXREGSECT && out.len() < size {
                if !seen.insert(cur) {
                    return Err(err("cycle detected in CFB mini-FAT chain"));
                }
                let start = (cur as usize)
                    .checked_mul(MINI_SECTOR_SIZE)
                    .ok_or_else(|| err("mini-sector offset overflow"))?;
                let end = start
                    .checked_add(MINI_SECTOR_SIZE)
                    .ok_or_else(|| err("mini-sector end overflow"))?;
                let slice = self
                    .mini_stream
                    .get(start..end)
                    .ok_or_else(|| err("mini-sector out of mini-stream bounds"))?;
                let need = (size - out.len()).min(MINI_SECTOR_SIZE);
                out.extend_from_slice(&slice[..need]);
                cur = self
                    .mini_fat
                    .get(cur as usize)
                    .copied()
                    .unwrap_or(ENDOFCHAIN);
            }
            if out.len() != size {
                return Err(err("truncated CFB mini-stream chain"));
            }
            Ok(out)
        } else {
            let mut out = Vec::with_capacity(size.min(self.data.len()));
            let mut cur = entry.start_sector;
            let mut seen = HashSet::new();
            while cur <= MAXREGSECT && out.len() < size {
                if !seen.insert(cur) {
                    return Err(err("cycle detected in CFB regular FAT chain"));
                }
                let slice = read_sector(self.data, self.sector_size, cur)
                    .ok_or_else(|| err("stream sector out of file bounds"))?;
                let need = (size - out.len()).min(self.sector_size);
                out.extend_from_slice(&slice[..need]);
                cur = self.fat.get(cur as usize).copied().unwrap_or(ENDOFCHAIN);
            }
            if out.len() != size {
                return Err(err("truncated CFB regular stream chain"));
            }
            Ok(out)
        }
    }
}

// ---------------------------------------------------------------------------
// AAF Structured Storage Property Stream Helpers
// ---------------------------------------------------------------------------

fn encode_utf16le_nul(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((s.len() + 1) * 2);
    for cu in s.encode_utf16() {
        out.extend_from_slice(&cu.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn decode_utf16_nul(bytes: &[u8], little_endian: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let cu = if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        };
        if cu == 0 {
            break;
        }
        units.push(cu);
    }
    String::from_utf16_lossy(&units)
}

fn encode_properties_stream(props: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let data_bytes: usize = props.iter().map(|(_, _, v)| v.len()).sum();
    let mut out = Vec::with_capacity(4 + props.len() * 6 + data_bytes);
    out.push(b'L'); // Little-endian byte order
    out.push(0x20); // AAF SS property stream version 32
    out.extend_from_slice(&(props.len() as u16).to_le_bytes());
    for (pid, form, val) in props {
        out.extend_from_slice(&pid.to_le_bytes());
        out.extend_from_slice(&form.to_le_bytes());
        out.extend_from_slice(&(val.len() as u16).to_le_bytes());
    }
    for (_, _, val) in props {
        out.extend_from_slice(val);
    }
    out
}

struct ParsedProps {
    little_endian: bool,
    map: HashMap<u16, (u16, Vec<u8>)>,
}

impl ParsedProps {
    fn decode(bytes: &[u8]) -> Result<Self, InterchangeError> {
        let err = |msg: &str| InterchangeError::new(InterchangeFormat::Aaf, msg);
        if bytes.len() < 4 {
            return Err(err("truncated AAF properties stream"));
        }
        let little_endian = match bytes[0] {
            b'L' => true,
            b'B' => false,
            _ => return Err(err("invalid AAF properties byte order marker")),
        };
        let read_u16 = |off: usize| -> Option<u16> {
            let s = bytes.get(off..off + 2)?;
            Some(if little_endian {
                u16::from_le_bytes([s[0], s[1]])
            } else {
                u16::from_be_bytes([s[0], s[1]])
            })
        };
        let count = read_u16(2).ok_or_else(|| err("missing property count"))? as usize;
        let table_end = 4usize
            .checked_add(
                count
                    .checked_mul(6)
                    .ok_or_else(|| err("property table overflow"))?,
            )
            .ok_or_else(|| err("property table end overflow"))?;
        if table_end > bytes.len() {
            return Err(err("truncated AAF property index table"));
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let off = 4 + i * 6;
            let pid = read_u16(off).ok_or_else(|| err("truncated pid"))?;
            let form = read_u16(off + 2).ok_or_else(|| err("truncated stored form"))?;
            let len = read_u16(off + 4).ok_or_else(|| err("truncated property length"))? as usize;
            entries.push((pid, form, len));
        }
        let mut cursor = table_end;
        let mut map = HashMap::with_capacity(count);
        for (pid, form, len) in entries {
            let end = cursor
                .checked_add(len)
                .ok_or_else(|| err("property payload offset overflow"))?;
            let val = bytes
                .get(cursor..end)
                .ok_or_else(|| err("truncated AAF property payload"))?;
            map.insert(pid, (form, val.to_vec()));
            cursor = end;
        }
        Ok(Self { little_endian, map })
    }

    fn get_form(&self, pid: u16) -> Option<u16> {
        self.map.get(&pid).map(|(form, _)| *form)
    }

    fn get_bytes(&self, pid: u16) -> Option<&[u8]> {
        self.map.get(&pid).map(|(_, v)| v.as_slice())
    }

    fn get_str(&self, pid: u16) -> Option<String> {
        let b = self.get_bytes(pid)?;
        Some(decode_utf16_nul(b, self.little_endian))
    }

    fn get_i64(&self, pid: u16) -> Option<i64> {
        let b = self.get_bytes(pid)?;
        if b.len() < 8 {
            return None;
        }
        Some(if self.little_endian {
            i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
        } else {
            i64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
        })
    }

    fn get_rational(&self, pid: u16) -> Option<(i32, i32)> {
        let b = self.get_bytes(pid)?;
        if b.len() < 8 {
            return None;
        }
        let (num, den) = if self.little_endian {
            (
                i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            )
        } else {
            (
                i32::from_be_bytes([b[0], b[1], b[2], b[3]]),
                i32::from_be_bytes([b[4], b[5], b[6], b[7]]),
            )
        };
        (den != 0).then_some((num, den))
    }

    fn get_auid(&self, pid: u16) -> Option<[u8; 16]> {
        let b = self.get_bytes(pid)?;
        if b.len() < 16 {
            return None;
        }
        let mut out = [0u8; 16];
        out.copy_from_slice(&b[..16]);
        Some(out)
    }

    fn get_mob_id(&self, pid: u16) -> Option<[u8; 32]> {
        let b = self.get_bytes(pid)?;
        if b.len() < 32 {
            return None;
        }
        let mut out = [0u8; 32];
        out.copy_from_slice(&b[..32]);
        Some(out)
    }
}

fn encode_rational(num: i32, den: i32) -> Vec<u8> {
    let mut v = Vec::with_capacity(8);
    v.extend_from_slice(&num.to_le_bytes());
    v.extend_from_slice(&den.to_le_bytes());
    v
}

/// Encodes a positive float ratio as an exact rational `(num, den)` with `den = 10_000`.
fn encode_gain_rational(gain: f64) -> Vec<u8> {
    let clamped = if gain.is_finite() {
        gain.clamp(0.0, 16.0)
    } else {
        1.0
    };
    let num = (clamped * 10_000.0).round() as i32;
    encode_rational(num, 10_000)
}

fn read_u32_endian(bytes: &[u8], off: usize, little_endian: bool) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(if little_endian {
        u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
    } else {
        u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])
    })
}

fn encode_vector_index(count: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + (count as usize) * 4);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes()); // next_free_key
    out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // last_free_key
    for k in 0..count {
        out.extend_from_slice(&k.to_le_bytes());
    }
    out
}

fn encode_set_index(key_pid: u16, key_size: u8, keys: &[[u8; 32]]) -> Vec<u8> {
    let count = keys.len() as u32;
    let ks = usize::from(key_size);
    let entry_size = 8 + ks;
    let mut out = Vec::with_capacity(17 + keys.len() * entry_size);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes()); // first_free_key
    out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // last_free_key
    out.extend_from_slice(&u32::from(key_pid).to_le_bytes()); // identification pid
    out.push(key_size);
    for (idx, key_bytes) in keys.iter().enumerate() {
        out.extend_from_slice(&(idx as u32).to_le_bytes()); // local_key
        out.extend_from_slice(&1u32.to_le_bytes()); // ref_count
        let take = ks.min(key_bytes.len());
        out.extend_from_slice(&key_bytes[..take]);
        if take < ks {
            out.resize(out.len() + (ks - take), 0);
        }
    }
    out
}

fn decode_vector_index(bytes: &[u8], little_endian: bool) -> Result<Vec<u32>, InterchangeError> {
    let err = |msg: &str| InterchangeError::new(InterchangeFormat::Aaf, msg);
    if bytes.len() < 12 {
        return Err(err("truncated AAF strong reference vector index"));
    }
    let count = read_u32_endian(bytes, 0, little_endian).unwrap_or(0) as usize;
    let needed = 12usize
        .checked_add(
            count
                .checked_mul(4)
                .ok_or_else(|| err("vector index overflow"))?,
        )
        .ok_or_else(|| err("vector index size overflow"))?;
    if needed > bytes.len() || count > MAX_DIR_ENTRIES {
        return Err(err(
            "AAF strong reference vector index truncated or out of bounds",
        ));
    }
    let mut keys = Vec::with_capacity(count.min(4096));
    let mut seen = HashSet::with_capacity(count.min(4096));
    for i in 0..count {
        let key = read_u32_endian(bytes, 12 + i * 4, little_endian).unwrap_or(0);
        if seen.insert(key) {
            keys.push(key);
        }
    }
    Ok(keys)
}

fn decode_set_index(bytes: &[u8], little_endian: bool) -> Result<Vec<u32>, InterchangeError> {
    let err = |msg: &str| InterchangeError::new(InterchangeFormat::Aaf, msg);
    if bytes.len() < 17 {
        return Err(err("truncated AAF strong reference set index"));
    }
    let count = read_u32_endian(bytes, 0, little_endian).unwrap_or(0) as usize;
    if count > MAX_DIR_ENTRIES {
        return Err(err("AAF strong reference set index count out of bounds"));
    }
    let key_size = usize::from(bytes[16]);
    let entry_size = 8usize
        .checked_add(key_size)
        .ok_or_else(|| err("set index entry size overflow"))?;
    let needed = 17usize
        .checked_add(
            count
                .checked_mul(entry_size)
                .ok_or_else(|| err("set index overflow"))?,
        )
        .ok_or_else(|| err("set index size overflow"))?;
    if needed > bytes.len() {
        return Err(err("AAF strong reference set index truncated"));
    }
    let mut keys = Vec::with_capacity(count.min(4096));
    let mut seen = HashSet::with_capacity(count.min(4096));
    for i in 0..count {
        let local_key = read_u32_endian(bytes, 17 + i * entry_size, little_endian).unwrap_or(0);
        if seen.insert(local_key) {
            keys.push(local_key);
        }
    }
    Ok(keys)
}

fn make_umid(kind: u8, index: u32) -> [u8; 32] {
    // SMPTE 330M basic UMID prefix + deterministic material number
    let mut id = [0u8; 32];
    id[0..12].copy_from_slice(&[
        0x06, 0x0A, 0x2B, 0x34, 0x01, 0x01, 0x01, 0x05, 0x01, 0x01, 0x0F, 0x20,
    ]);
    id[12] = 0x13;
    id[16] = kind;
    id[28..32].copy_from_slice(&index.to_be_bytes());
    id
}

fn add_strong_ref_vector(
    parent: &mut CfbNode,
    props: &mut Vec<(u16, u16, Vec<u8>)>,
    pid: u16,
    base_name: &str,
    items: Vec<CfbNode>,
) {
    props.push((pid, SF_STRONG_REF_VECTOR, encode_utf16le_nul(base_name)));
    let index_name = format!("{base_name} index");
    parent.add_child(CfbNode::stream(
        index_name,
        encode_vector_index(items.len() as u32),
    ));
    for (i, mut child) in items.into_iter().enumerate() {
        child.name = format!("{base_name}{{{i:x}}}");
        parent.add_child(child);
    }
}

fn add_strong_ref_set(
    parent: &mut CfbNode,
    props: &mut Vec<(u16, u16, Vec<u8>)>,
    pid: u16,
    base_name: &str,
    key_pid: u16,
    key_size: u8,
    items: Vec<([u8; 32], CfbNode)>,
) {
    props.push((pid, SF_STRONG_REF_SET, encode_utf16le_nul(base_name)));
    let keys: Vec<[u8; 32]> = items.iter().map(|(k, _)| *k).collect();
    let index_name = format!("{base_name} index");
    parent.add_child(CfbNode::stream(
        index_name,
        encode_set_index(key_pid, key_size, &keys),
    ));
    for (i, (_, mut child)) in items.into_iter().enumerate() {
        child.name = format!("{base_name}{{{i:x}}}");
        parent.add_child(child);
    }
}

// ---------------------------------------------------------------------------
// AAF Audio-Stem Export
// ---------------------------------------------------------------------------

struct AafStemClip {
    id: String,
    media_id: String,
    from: i64,
    duration: i64,
    source_start: i64,
    speed: f64,
    volume_db: f64,
    fade_in_sec: f64,
    fade_out_sec: f64,
}

struct AafStemTrack {
    id: String,
    clips: Vec<AafStemClip>,
}

fn build_control_point(time_frac: f64, value_gain: f64) -> CfbNode {
    let mut node = CfbNode::storage("", CLSID_CONTROL_POINT);
    let t_num = (time_frac.clamp(0.0, 1.0) * 10_000.0).round() as i32;
    let props = vec![
        (PID_CP_TIME, SF_DATA, encode_rational(t_num, 10_000)),
        (PID_CP_VALUE, SF_DATA, encode_gain_rational(value_gain)),
    ];
    node.add_child(CfbNode::stream(
        "properties",
        encode_properties_stream(&props),
    ));
    node
}

fn build_source_clip_node(
    length: i64,
    master_umid: [u8; 32],
    slot_id: u32,
    start_time: i64,
) -> CfbNode {
    let mut node = CfbNode::storage("", CLSID_SOURCE_CLIP);
    let props = vec![
        (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
        (PID_LENGTH, SF_DATA, length.to_le_bytes().to_vec()),
        (PID_SRC_ID, SF_DATA, master_umid.to_vec()),
        (PID_SRC_SLOT_ID, SF_DATA, slot_id.to_le_bytes().to_vec()),
        (
            PID_SRC_START_TIME,
            SF_DATA,
            start_time.to_le_bytes().to_vec(),
        ),
    ];
    node.add_child(CfbNode::stream(
        "properties",
        encode_properties_stream(&props),
    ));
    node
}

fn build_audio_component(clip: &AafStemClip, master_umid: [u8; 32], fps: f64) -> CfbNode {
    let mut inner = build_source_clip_node(clip.duration, master_umid, 1, clip.source_start);

    // Optional speed OperationGroup wrapper
    if (clip.speed - 1.0).abs() > 1e-6 {
        let mut op = CfbNode::storage("", CLSID_OPERATION_GROUP);
        let mut props = vec![
            (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
            (PID_LENGTH, SF_DATA, clip.duration.to_le_bytes().to_vec()),
            (PID_OP_OPERATION, SF_DATA, AUID_OP_AUDIO_SPEED.to_vec()),
        ];
        add_strong_ref_vector(
            &mut op,
            &mut props,
            PID_OP_INPUT_SEGMENTS,
            "InputSegments-b02",
            vec![inner],
        );
        let mut param = CfbNode::storage("", CLSID_CONSTANT_VALUE);
        let p_props = vec![
            (PID_PARAM_DEF, SF_DATA, AUID_PARAM_SPEED_RATIO.to_vec()),
            (PID_CONST_VALUE, SF_DATA, encode_gain_rational(clip.speed)),
        ];
        param.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&p_props),
        ));
        add_strong_ref_vector(
            &mut op,
            &mut props,
            PID_OP_PARAMETERS,
            "Parameters-b03",
            vec![param],
        );
        op.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&props),
        ));
        inner = op;
    }

    let has_gain = clip.volume_db.abs() > 1e-4;
    let has_fades = clip.fade_in_sec > 1e-6 || clip.fade_out_sec > 1e-6;
    if !has_gain && !has_fades {
        return inner;
    }

    // Wrap in MonoAudioGain OperationGroup with ConstantValue (static gain) and/or VaryingValue (linear fades)
    let mut op = CfbNode::storage("", CLSID_OPERATION_GROUP);
    let mut props = vec![
        (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
        (PID_LENGTH, SF_DATA, clip.duration.to_le_bytes().to_vec()),
        (PID_OP_OPERATION, SF_DATA, AUID_OP_MONO_AUDIO_GAIN.to_vec()),
    ];
    add_strong_ref_vector(
        &mut op,
        &mut props,
        PID_OP_INPUT_SEGMENTS,
        "InputSegments-b02",
        vec![inner],
    );

    let gain = db_to_gain(clip.volume_db);
    let mut params = Vec::new();
    if has_fades {
        let clip_secs = (clip.duration as f64 / fps).max(1e-6);
        let fi_frac = (clip.fade_in_sec / clip_secs).clamp(0.0, 1.0);
        let fo_frac = (clip.fade_out_sec / clip_secs).clamp(0.0, 1.0);
        let mut points = Vec::with_capacity(4);
        if fi_frac > 1e-6 {
            points.push(build_control_point(0.0, 0.0));
            points.push(build_control_point(fi_frac, gain));
        } else {
            points.push(build_control_point(0.0, gain));
        }
        if fo_frac > 1e-6 {
            let fo_start = (1.0 - fo_frac).max(fi_frac);
            points.push(build_control_point(fo_start, gain));
            points.push(build_control_point(1.0, 0.0));
        } else {
            points.push(build_control_point(1.0, gain));
        }
        let mut vv = CfbNode::storage("", CLSID_VARYING_VALUE);
        let mut vv_props = vec![
            (PID_PARAM_DEF, SF_DATA, AUID_PARAM_AMPLITUDE.to_vec()),
            (PID_VARYING_INTERP, SF_DATA, AUID_INTERP_LINEAR.to_vec()),
        ];
        add_strong_ref_vector(
            &mut vv,
            &mut vv_props,
            PID_VARYING_POINTS,
            "PointList-4e02",
            points,
        );
        vv.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&vv_props),
        ));
        params.push(vv);
    } else {
        let mut cv = CfbNode::storage("", CLSID_CONSTANT_VALUE);
        let cv_props = vec![
            (PID_PARAM_DEF, SF_DATA, AUID_PARAM_AMPLITUDE.to_vec()),
            (PID_CONST_VALUE, SF_DATA, encode_gain_rational(gain)),
        ];
        cv.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&cv_props),
        ));
        params.push(cv);
    }

    add_strong_ref_vector(
        &mut op,
        &mut props,
        PID_OP_PARAMETERS,
        "Parameters-b03",
        params,
    );
    op.add_child(CfbNode::stream(
        "properties",
        encode_properties_stream(&props),
    ));
    op
}

/// Exports a [`Project`]'s multi-track audio stems (and optionally embedded video audio) to a
/// binary Compound File Binary AAF (`.aaf`) buffer.
pub fn export_aaf(
    project: &Project,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<Vec<u8>>, InterchangeError> {
    let mut warnings = Vec::new();
    warn_unrepresented_project_features(project, InterchangeFormat::Aaf, &mut warnings);

    let fps = sanitize_fps(project.fps);
    let edit_rate = to_rate(fps).normalized();
    let sample_rate = options.sample_rate.unwrap_or(DEFAULT_SAMPLE_RATE).max(8000);
    let seq_name = options
        .name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Audio Stems".to_owned());

    let (video_tracks, audio_tracks) = partition_project_tracks(project);
    if !video_tracks.is_empty() {
        warnings.push(InterchangeWarning::info(
            "aaf_audio_stems_only",
            None,
            None,
            format!(
                "audio-stem AAF omits {} video picture track(s); exporting multi-track audio stems",
                video_tracks.len()
            ),
        ));
    }

    let mut stems: Vec<AafStemTrack> = Vec::new();

    // Dedicated audio tracks
    for track in &audio_tracks {
        let mut items: Vec<_> = project
            .timeline
            .audio
            .iter()
            .filter(|a| a.track_id == track.id)
            .collect();
        items.sort_by_key(|a| a.from);
        let clips = items
            .into_iter()
            .map(|a| {
                let src_fps = sanitize_fps(a.source_fps.unwrap_or(fps));
                AafStemClip {
                    id: a.id.clone(),
                    media_id: a.media_id.clone(),
                    from: a.from.max(0),
                    duration: a.duration_in_frames.max(1),
                    source_start: rational_to_frames(a.source_start_exact.max(0.0), src_fps, fps)
                        .max(0),
                    speed: if a.speed.is_finite() && a.speed > 0.0 {
                        a.speed
                    } else {
                        1.0
                    },
                    volume_db: a.volume,
                    fade_in_sec: a.fade_in.0,
                    fade_out_sec: a.fade_out.0,
                }
            })
            .collect();
        stems.push(AafStemTrack {
            id: track.id.clone(),
            clips,
        });
    }

    // Embedded audio from unmuted video clips (if enabled)
    if options.include_embedded_audio {
        for vtrack in &video_tracks {
            let mut embedded_clips = Vec::new();
            let mut layers: Vec<_> = project
                .timeline
                .layers
                .iter()
                .filter(|l| l.track_id == vtrack.id)
                .collect();
            layers.sort_by_key(|l| l.from);
            for layer in layers {
                if let Content::Video {
                    media_id,
                    clip,
                    embedded_audio,
                    ..
                } = &layer.content
                    && !embedded_audio.muted
                    && embedded_audio.has_src
                {
                    let src_fps =
                        sanitize_fps(embedded_audio.source_fps.or(clip.source_fps).unwrap_or(fps));
                    embedded_clips.push(AafStemClip {
                        id: format!("{}-audio", layer.id),
                        media_id: media_id.clone(),
                        from: layer.from.max(0),
                        duration: layer.duration_in_frames.max(1),
                        source_start: rational_to_frames(
                            clip.span_source_start.max(0.0),
                            src_fps,
                            fps,
                        )
                        .max(0),
                        speed: if embedded_audio.speed.is_finite() && embedded_audio.speed > 0.0 {
                            embedded_audio.speed
                        } else {
                            1.0
                        },
                        volume_db: embedded_audio.volume,
                        fade_in_sec: embedded_audio.fade_in.0,
                        fade_out_sec: embedded_audio.fade_out.0,
                    });
                }
            }
            if !embedded_clips.is_empty() {
                stems.push(AafStemTrack {
                    id: format!("{}-audio", vtrack.id),
                    clips: embedded_clips,
                });
            }
        }
    }

    // Collect distinct audio media assets and assign MasterMob + SourceMob UMIDs
    let mut media_order: Vec<String> = Vec::new();
    let mut master_umids: HashMap<String, [u8; 32]> = HashMap::new();
    let mut source_umids: HashMap<String, [u8; 32]> = HashMap::new();

    for stem in &stems {
        for clip in &stem.clips {
            if !master_umids.contains_key(&clip.media_id) {
                let idx = (media_order.len() + 1) as u32;
                media_order.push(clip.media_id.clone());
                master_umids.insert(clip.media_id.clone(), make_umid(2, idx));
                source_umids.insert(clip.media_id.clone(), make_umid(3, idx));
                if !project.media.contains_key(&clip.media_id) {
                    warnings.push(InterchangeWarning::warning(
                        "missing_media_reference",
                        Some(stem.id.clone()),
                        Some(clip.id.clone()),
                        format!(
                            "audio media `{}` has no resolved file path for AAF NetworkLocator",
                            clip.media_id
                        ),
                    ));
                }
            }
        }
    }

    let mut mobs: Vec<([u8; 32], CfbNode)> = Vec::with_capacity(1 + media_order.len() * 2);

    // 1. CompositionMob
    let comp_umid = make_umid(1, 1);
    let mut comp_mob = CfbNode::storage("", CLSID_COMPOSITION_MOB);
    let mut comp_props = vec![
        (PID_MOB_ID, SF_DATA, comp_umid.to_vec()),
        (PID_MOB_NAME, SF_DATA, encode_utf16le_nul(&seq_name)),
    ];

    let mut comp_slots: Vec<CfbNode> = Vec::with_capacity(stems.len() + 1);
    for (slot_idx, stem) in stems.iter().enumerate() {
        let slot_id = (slot_idx + 1) as u32;
        let mut seq_components: Vec<CfbNode> = Vec::new();
        let mut cursor = 0i64;
        let mut prev_clip_id: Option<&str> = None;

        for clip in &stem.clips {
            if clip.from > cursor {
                let gap_len = clip.from - cursor;
                let mut filler = CfbNode::storage("", CLSID_FILLER);
                let f_props = vec![
                    (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
                    (PID_LENGTH, SF_DATA, gap_len.to_le_bytes().to_vec()),
                ];
                filler.add_child(CfbNode::stream(
                    "properties",
                    encode_properties_stream(&f_props),
                ));
                seq_components.push(filler);
            } else if clip.from < cursor {
                warnings.push(InterchangeWarning::warning(
                    "overlapping_clips",
                    Some(stem.id.clone()),
                    Some(clip.id.clone()),
                    format!(
                        "audio clip `{}` starts at frame {} before previous clip end {cursor}; clamped in AAF sequence",
                        clip.id, clip.from
                    ),
                ));
            }

            if let Some(prev_id) = prev_clip_id
                && let Some(tr) = project.timeline.transitions.iter().find(|t| {
                    t.track_id == stem.id && t.left_clip_id == prev_id && t.right_clip_id == clip.id
                })
            {
                let (lp, rp) = portions(tr.duration_in_frames, tr.alignment);
                let tr_len = (lp + rp).round().max(1.0) as i64;
                let cut_pt = lp.round().max(0.0) as i64;
                let mut tr_node = CfbNode::storage("", CLSID_TRANSITION);
                let mut op = CfbNode::storage("OperationGroup-1702", CLSID_OPERATION_GROUP);
                let op_props = vec![
                    (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
                    (PID_LENGTH, SF_DATA, tr_len.to_le_bytes().to_vec()),
                    (PID_OP_OPERATION, SF_DATA, AUID_OP_AUDIO_DISSOLVE.to_vec()),
                ];
                op.add_child(CfbNode::stream(
                    "properties",
                    encode_properties_stream(&op_props),
                ));
                let tr_props = vec![
                    (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
                    (PID_LENGTH, SF_DATA, tr_len.to_le_bytes().to_vec()),
                    (PID_TR_CUT_POINT, SF_DATA, cut_pt.to_le_bytes().to_vec()),
                    (
                        PID_TR_OP_GROUP,
                        SF_STRONG_REF,
                        encode_utf16le_nul("OperationGroup-1702"),
                    ),
                ];
                tr_node.add_child(op);
                tr_node.add_child(CfbNode::stream(
                    "properties",
                    encode_properties_stream(&tr_props),
                ));
                seq_components.push(tr_node);
            }

            let master_umid = master_umids
                .get(&clip.media_id)
                .copied()
                .unwrap_or_else(|| make_umid(2, 0));
            seq_components.push(build_audio_component(clip, master_umid, fps));
            cursor = cursor.max(clip.from).saturating_add(clip.duration);
            prev_clip_id = Some(clip.id.as_str());
        }

        let mut seq_node = CfbNode::storage("Segment-4803", CLSID_SEQUENCE);
        let mut seq_props = vec![
            (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
            (PID_LENGTH, SF_DATA, cursor.to_le_bytes().to_vec()),
        ];
        add_strong_ref_vector(
            &mut seq_node,
            &mut seq_props,
            PID_SEQ_COMPONENTS,
            "Components-1001",
            seq_components,
        );
        seq_node.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&seq_props),
        ));

        let mut slot = CfbNode::storage("", CLSID_TIMELINE_MOB_SLOT);
        let slot_props = vec![
            (PID_SLOT_ID, SF_DATA, slot_id.to_le_bytes().to_vec()),
            (PID_SLOT_NAME, SF_DATA, encode_utf16le_nul(&stem.id)),
            (
                PID_SLOT_SEGMENT,
                SF_STRONG_REF,
                encode_utf16le_nul("Segment-4803"),
            ),
            (PID_SLOT_PHYS_TRACK, SF_DATA, slot_id.to_le_bytes().to_vec()),
            (
                PID_SLOT_EDIT_RATE,
                SF_DATA,
                encode_rational(edit_rate.num as i32, edit_rate.den as i32),
            ),
            (PID_SLOT_ORIGIN, SF_DATA, 0i64.to_le_bytes().to_vec()),
        ];
        slot.add_child(seq_node);
        slot.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&slot_props),
        ));
        comp_slots.push(slot);
    }

    // Optional EventMobSlot for markers
    if !options.markers.is_empty() {
        let marker_slot_id = (stems.len() + 1) as u32;
        let marker_nodes: Vec<CfbNode> = options
            .markers
            .iter()
            .map(|m| {
                let mut cm = CfbNode::storage("", CLSID_COMMENT_MARKER);
                let text = if !m.label.is_empty() {
                    m.label.as_str()
                } else {
                    m.comment.as_str()
                };
                let props = vec![
                    (
                        PID_EVENT_POSITION,
                        SF_DATA,
                        m.frame.max(0).to_le_bytes().to_vec(),
                    ),
                    (PID_EVENT_COMMENT, SF_DATA, encode_utf16le_nul(text)),
                ];
                cm.add_child(CfbNode::stream(
                    "properties",
                    encode_properties_stream(&props),
                ));
                cm
            })
            .collect();
        let mut seq_node = CfbNode::storage("Segment-4803", CLSID_SEQUENCE);
        let mut seq_props = vec![
            (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
            (
                PID_LENGTH,
                SF_DATA,
                project.length_in_frames().to_le_bytes().to_vec(),
            ),
        ];
        add_strong_ref_vector(
            &mut seq_node,
            &mut seq_props,
            PID_SEQ_COMPONENTS,
            "Components-1001",
            marker_nodes,
        );
        seq_node.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&seq_props),
        ));

        let mut ev_slot = CfbNode::storage("", CLSID_EVENT_MOB_SLOT);
        let ev_props = vec![
            (PID_SLOT_ID, SF_DATA, marker_slot_id.to_le_bytes().to_vec()),
            (PID_SLOT_NAME, SF_DATA, encode_utf16le_nul("Markers")),
            (
                PID_SLOT_SEGMENT,
                SF_STRONG_REF,
                encode_utf16le_nul("Segment-4803"),
            ),
            (
                PID_SLOT_EDIT_RATE,
                SF_DATA,
                encode_rational(edit_rate.num as i32, edit_rate.den as i32),
            ),
        ];
        ev_slot.add_child(seq_node);
        ev_slot.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&ev_props),
        ));
        comp_slots.push(ev_slot);
    }

    add_strong_ref_vector(
        &mut comp_mob,
        &mut comp_props,
        PID_MOB_SLOTS,
        "Slots-4403",
        comp_slots,
    );
    comp_mob.add_child(CfbNode::stream(
        "properties",
        encode_properties_stream(&comp_props),
    ));
    mobs.push((comp_umid, comp_mob));

    // 2. MasterMobs + SourceMobs (with WAVEPCMDescriptor + NetworkLocator)
    let fallback_len = project.length_in_frames().max(1);
    for media_id in &media_order {
        let master_umid = master_umids
            .get(media_id)
            .copied()
            .unwrap_or_else(|| make_umid(2, 0));
        let source_umid = source_umids
            .get(media_id)
            .copied()
            .unwrap_or_else(|| make_umid(3, 0));
        let raw_path = project
            .media
            .get(media_id)
            .map(String::as_str)
            .unwrap_or("");
        let media_name = if raw_path.is_empty() {
            media_id.clone()
        } else {
            basename_of(raw_path)
        };

        // MasterMob
        let mut master_mob = CfbNode::storage("", CLSID_MASTER_MOB);
        let mut m_props = vec![
            (PID_MOB_ID, SF_DATA, master_umid.to_vec()),
            (PID_MOB_NAME, SF_DATA, encode_utf16le_nul(&media_name)),
        ];
        let mut m_slot = CfbNode::storage("", CLSID_TIMELINE_MOB_SLOT);
        let mut m_sc = build_source_clip_node(fallback_len, source_umid, 1, 0);
        m_sc.name = "Segment-4803".to_owned();
        let ms_props = vec![
            (PID_SLOT_ID, SF_DATA, 1u32.to_le_bytes().to_vec()),
            (PID_SLOT_NAME, SF_DATA, encode_utf16le_nul(media_id)),
            (
                PID_SLOT_SEGMENT,
                SF_STRONG_REF,
                encode_utf16le_nul("Segment-4803"),
            ),
            (
                PID_SLOT_EDIT_RATE,
                SF_DATA,
                encode_rational(edit_rate.num as i32, edit_rate.den as i32),
            ),
            (PID_SLOT_ORIGIN, SF_DATA, 0i64.to_le_bytes().to_vec()),
        ];
        m_slot.add_child(m_sc);
        m_slot.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&ms_props),
        ));
        add_strong_ref_vector(
            &mut master_mob,
            &mut m_props,
            PID_MOB_SLOTS,
            "Slots-4403",
            vec![m_slot],
        );
        master_mob.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&m_props),
        ));
        mobs.push((master_umid, master_mob));

        // SourceMob with WAVEPCMDescriptor + NetworkLocator
        let mut source_mob = CfbNode::storage("", CLSID_SOURCE_MOB);
        let mut desc = CfbNode::storage("EssenceDescription-4701", CLSID_WAVE_PCM_DESCRIPTOR);
        let mut desc_props = vec![
            (
                PID_FILE_SAMPLE_RATE,
                SF_DATA,
                encode_rational(sample_rate as i32, 1),
            ),
            (
                PID_FILE_LENGTH,
                SF_DATA,
                ((fallback_len as f64 / fps * f64::from(sample_rate)).round() as i64)
                    .to_le_bytes()
                    .to_vec(),
            ),
            (PID_SOUND_QUANT_BITS, SF_DATA, 24u32.to_le_bytes().to_vec()),
            (
                PID_SOUND_SAMPLE_RATE,
                SF_DATA,
                encode_rational(sample_rate as i32, 1),
            ),
            (PID_SOUND_CHANNELS, SF_DATA, 2u32.to_le_bytes().to_vec()),
        ];
        if !raw_path.is_empty() {
            let mut locator = CfbNode::storage("", CLSID_NETWORK_LOCATOR);
            let url = path_to_file_url(raw_path);
            let loc_props = vec![(PID_NET_LOCATOR_URL, SF_DATA, encode_utf16le_nul(&url))];
            locator.add_child(CfbNode::stream(
                "properties",
                encode_properties_stream(&loc_props),
            ));
            add_strong_ref_vector(
                &mut desc,
                &mut desc_props,
                PID_ESSENCE_LOCATOR,
                "Locator-2f01",
                vec![locator],
            );
        }
        desc.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&desc_props),
        ));

        let s_props = vec![
            (PID_MOB_ID, SF_DATA, source_umid.to_vec()),
            (PID_MOB_NAME, SF_DATA, encode_utf16le_nul(media_id)),
            (
                PID_SRC_MOB_DESC,
                SF_STRONG_REF,
                encode_utf16le_nul("EssenceDescription-4701"),
            ),
        ];
        source_mob.add_child(desc);
        source_mob.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&s_props),
        ));
        mobs.push((source_umid, source_mob));
    }

    // 3. ContentStorage -> Header -> Root Storage
    let mut content = CfbNode::storage("Content-3b03", CLSID_CONTENT_STORAGE);
    let mut content_props = Vec::new();
    add_strong_ref_set(
        &mut content,
        &mut content_props,
        PID_CONTENT_MOBS,
        "Mobs-1901",
        PID_MOB_ID,
        32,
        mobs,
    );
    content.add_child(CfbNode::stream(
        "properties",
        encode_properties_stream(&content_props),
    ));

    let mut header = CfbNode::storage("Header-2", CLSID_HEADER);
    let hdr_props = vec![
        (
            PID_HDR_BYTE_ORDER,
            SF_DATA,
            0x4949u16.to_le_bytes().to_vec(),
        ),
        (
            PID_HDR_CONTENT,
            SF_STRONG_REF,
            encode_utf16le_nul("Content-3b03"),
        ),
        (PID_HDR_VERSION, SF_DATA, vec![0x01, 0x00, 0x01, 0x00]),
    ];
    header.add_child(content);
    header.add_child(CfbNode::stream(
        "properties",
        encode_properties_stream(&hdr_props),
    ));

    let mut root = CfbNode::storage("Root Entry", CLSID_AAF_ROOT);
    root.add_child(header);

    let bytes = write_cfb(&root)?;
    Ok(InterchangeResult::new(bytes, warnings))
}

// ---------------------------------------------------------------------------
// AAF Audio-Stem Import
// ---------------------------------------------------------------------------

struct AafVisitBudget {
    objects_left: usize,
    clips_left: usize,
}

impl AafVisitBudget {
    fn new() -> Self {
        Self {
            objects_left: MAX_AAF_VISITED_OBJECTS,
            clips_left: MAX_AAF_CLIPS,
        }
    }

    fn visit_object(&mut self) -> Result<(), InterchangeError> {
        if self.objects_left == 0 {
            return Err(InterchangeError::new(
                InterchangeFormat::Aaf,
                format!("AAF object traversal exceeded limit ({MAX_AAF_VISITED_OBJECTS})"),
            ));
        }
        self.objects_left -= 1;
        Ok(())
    }

    fn visit_clip(&mut self) -> Result<(), InterchangeError> {
        if self.clips_left == 0 {
            return Err(InterchangeError::new(
                InterchangeFormat::Aaf,
                format!("AAF clip count exceeded limit ({MAX_AAF_CLIPS})"),
            ));
        }
        self.clips_left -= 1;
        Ok(())
    }
}

fn cfb_child(children: &HashMap<String, u32>, name: &str) -> Option<u32> {
    children.get(&name.to_ascii_lowercase()).copied()
}

fn read_object_props(
    cfb: &CfbReader<'_>,
    storage_id: u32,
    budget: &mut AafVisitBudget,
) -> Result<(HashMap<String, u32>, ParsedProps), InterchangeError> {
    budget.visit_object()?;
    let children = cfb.children_of(storage_id);
    let prop_id = cfb_child(&children, "properties").ok_or_else(|| {
        InterchangeError::new(
            InterchangeFormat::Aaf,
            "AAF object storage is missing `properties` stream",
        )
    })?;
    let bytes = cfb.read_stream(prop_id)?;
    let props = ParsedProps::decode(&bytes)?;
    Ok((children, props))
}

fn read_strong_ref_children(
    cfb: &CfbReader<'_>,
    children: &HashMap<String, u32>,
    props: &ParsedProps,
    pid: u16,
) -> Result<Vec<u32>, InterchangeError> {
    let Some(base) = props.get_str(pid) else {
        return Ok(Vec::new());
    };
    let form = props.get_form(pid);
    let base_lower = base.to_ascii_lowercase();
    let index_name = format!("{base_lower} index");
    if let Some(&idx_stream_id) = children.get(&index_name) {
        let idx_bytes = cfb.read_stream(idx_stream_id)?;
        let keys = if form == Some(SF_STRONG_REF_SET) {
            decode_set_index(&idx_bytes, props.little_endian)?
        } else {
            decode_vector_index(&idx_bytes, props.little_endian)?
        };
        let mut out = Vec::with_capacity(keys.len().min(4096));
        let mut seen_ids = HashSet::with_capacity(keys.len().min(4096));
        for k in keys {
            let child_name = format!("{base_lower}{{{k:x}}}");
            if let Some(&cid) = children.get(&child_name)
                && seen_ids.insert(cid)
            {
                out.push(cid);
            }
        }
        Ok(out)
    } else {
        // Fallback: collect matching `{...}` prefix children sorted by key
        let prefix = format!("{base_lower}{{");
        let mut found: Vec<(String, u32)> = children
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(k, &id)| (k.clone(), id))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        let mut seen_ids = HashSet::with_capacity(found.len());
        let mut out = Vec::with_capacity(found.len());
        for (_, id) in found {
            if seen_ids.insert(id) {
                out.push(id);
            }
        }
        Ok(out)
    }
}

struct DecodedSourceMob {
    name: String,
    url: Option<String>,
}

struct DecodedMasterMob {
    name: String,
    source_mob_id: Option<[u8; 32]>,
    media_id_hint: Option<String>,
}

struct UnwrappedClip {
    length: i64,
    source_mob_id: [u8; 32],
    source_start: i64,
    speed: f64,
    volume_db: f64,
    fade_in_sec: f64,
    fade_out_sec: f64,
}

fn unwrap_aaf_component(
    cfb: &CfbReader<'_>,
    node_id: u32,
    fps: f64,
    track_id: &str,
    depth: usize,
    budget: &mut AafVisitBudget,
    warnings: &mut Vec<InterchangeWarning>,
) -> Result<Option<UnwrappedClip>, InterchangeError> {
    if depth >= MAX_TRAVERSAL_DEPTH {
        warnings.push(InterchangeWarning::warning(
            "aaf_depth_limit",
            Some(track_id.to_owned()),
            None,
            "AAF OperationGroup nesting exceeded safety depth limit",
        ));
        return Ok(None);
    }
    let Some(entry) = cfb.entries.get(node_id as usize) else {
        return Ok(None);
    };
    let clsid = entry.clsid;
    let (children, props) = read_object_props(cfb, node_id, budget)?;

    if clsid == CLSID_SOURCE_CLIP {
        let length = props.get_i64(PID_LENGTH).unwrap_or(0).max(1);
        let source_mob_id = props.get_mob_id(PID_SRC_ID).unwrap_or([0u8; 32]);
        let source_start = props.get_i64(PID_SRC_START_TIME).unwrap_or(0).max(0);
        return Ok(Some(UnwrappedClip {
            length,
            source_mob_id,
            source_start,
            speed: 1.0,
            volume_db: 0.0,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
        }));
    }

    if clsid == CLSID_OPERATION_GROUP {
        let op_len = props.get_i64(PID_LENGTH).unwrap_or(0).max(1);
        let op_auid = props.get_auid(PID_OP_OPERATION).unwrap_or([0u8; 16]);
        let inputs = read_strong_ref_children(cfb, &children, &props, PID_OP_INPUT_SEGMENTS)?;
        let Some(&first_input) = inputs.first() else {
            return Ok(None);
        };
        let Some(mut clip) =
            unwrap_aaf_component(cfb, first_input, fps, track_id, depth + 1, budget, warnings)?
        else {
            return Ok(None);
        };
        clip.length = op_len;

        let params = read_strong_ref_children(cfb, &children, &props, PID_OP_PARAMETERS)?;
        if op_auid == AUID_OP_MONO_AUDIO_GAIN {
            for param_id in params {
                let Some(p_entry) = cfb.entries.get(param_id as usize) else {
                    continue;
                };
                let (p_children, p_props) = read_object_props(cfb, param_id, budget)?;
                if p_entry.clsid == CLSID_CONSTANT_VALUE {
                    if let Some((num, den)) = p_props.get_rational(PID_CONST_VALUE) {
                        let gain = f64::from(num) / f64::from(den);
                        clip.volume_db = gain_to_db(gain);
                    }
                } else if p_entry.clsid == CLSID_VARYING_VALUE {
                    let cp_ids =
                        read_strong_ref_children(cfb, &p_children, &p_props, PID_VARYING_POINTS)?;
                    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(cp_ids.len());
                    for cp_id in cp_ids {
                        let (_, cp_props) = read_object_props(cfb, cp_id, budget)?;
                        if let (Some((tn, td)), Some((vn, vd))) = (
                            cp_props.get_rational(PID_CP_TIME),
                            cp_props.get_rational(PID_CP_VALUE),
                        ) {
                            pts.push((
                                f64::from(tn) / f64::from(td),
                                f64::from(vn) / f64::from(vd),
                            ));
                        }
                    }
                    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let clip_secs = (clip.length as f64 / fps).max(1e-6);
                    let peak_gain = pts.iter().map(|(_, g)| *g).fold(0.0f64, f64::max);
                    if peak_gain > 0.0 {
                        clip.volume_db = gain_to_db(peak_gain);
                    }
                    if pts.len() >= 2 && pts[0].0 <= 1e-4 && pts[0].1 <= 1e-4 && pts[1].1 > 1e-4 {
                        clip.fade_in_sec = (pts[1].0 * clip_secs).max(0.0);
                    }
                    if pts.len() >= 2 {
                        let last = pts[pts.len() - 1];
                        let prev = pts[pts.len() - 2];
                        if last.0 >= 0.999 && last.1 <= 1e-4 && prev.1 > 1e-4 {
                            clip.fade_out_sec = ((1.0 - prev.0) * clip_secs).max(0.0);
                        }
                    }
                }
            }
        } else if op_auid == AUID_OP_AUDIO_SPEED {
            for param_id in params {
                let (_, p_props) = read_object_props(cfb, param_id, budget)?;
                if let Some((num, den)) = p_props.get_rational(PID_CONST_VALUE) {
                    let raw = f64::from(num) / f64::from(den);
                    clip.speed = clamp_speed_with_warning(raw, Some(track_id), None, warnings);
                }
            }
        } else {
            warnings.push(InterchangeWarning::warning(
                "unsupported_effect",
                Some(track_id.to_owned()),
                None,
                format!(
                    "unsupported AAF OperationGroup ({:02x}{:02x}{:02x}{:02x}...) on track `{track_id}` ignored; underlying audio clip preserved",
                    op_auid[0], op_auid[1], op_auid[2], op_auid[3]
                ),
            ));
        }

        return Ok(Some(clip));
    }

    Ok(None)
}

/// Imports a binary Compound File Binary audio-stem AAF (`.aaf`) buffer into an [`ImportedProject`].
pub fn import_aaf(
    bytes: &[u8],
    options: &InterchangeOptions,
) -> Result<InterchangeResult<ImportedProject>, InterchangeError> {
    let cfb = CfbReader::open(bytes)?;
    let mut budget = AafVisitBudget::new();
    let root_children = cfb.children_of(0);
    let header_id = cfb_child(&root_children, "Header-2")
        .or_else(|| {
            root_children
                .iter()
                .find(|(k, _)| k.starts_with("header"))
                .map(|(_, &id)| id)
        })
        .ok_or_else(|| {
            InterchangeError::new(
                InterchangeFormat::Aaf,
                "AAF container is missing `Header-2` storage",
            )
        })?;

    let (hdr_children, hdr_props) = read_object_props(&cfb, header_id, &mut budget)?;
    let content_name = hdr_props
        .get_str(PID_HDR_CONTENT)
        .unwrap_or_else(|| "Content-3b03".to_owned());
    let content_id = cfb_child(&hdr_children, &content_name).ok_or_else(|| {
        InterchangeError::new(
            InterchangeFormat::Aaf,
            format!("AAF Header is missing ContentStorage `{content_name}`"),
        )
    })?;

    let (content_children, content_props) = read_object_props(&cfb, content_id, &mut budget)?;
    let mob_ids =
        read_strong_ref_children(&cfb, &content_children, &content_props, PID_CONTENT_MOBS)?;

    let mut warnings = Vec::new();
    let mut comp_mob_ids: Vec<u32> = Vec::new();
    let mut master_mobs: HashMap<[u8; 32], DecodedMasterMob> = HashMap::new();
    let mut source_mobs: HashMap<[u8; 32], DecodedSourceMob> = HashMap::new();

    for mob_storage_id in mob_ids {
        let Some(entry) = cfb.entries.get(mob_storage_id as usize) else {
            continue;
        };
        let clsid = entry.clsid;
        let (mob_children, mob_props) = read_object_props(&cfb, mob_storage_id, &mut budget)?;
        let mob_umid = mob_props.get_mob_id(PID_MOB_ID).unwrap_or([0u8; 32]);
        let mob_name = mob_props.get_str(PID_MOB_NAME).unwrap_or_default();

        if clsid == CLSID_COMPOSITION_MOB {
            comp_mob_ids.push(mob_storage_id);
        } else if clsid == CLSID_MASTER_MOB {
            let slot_ids =
                read_strong_ref_children(&cfb, &mob_children, &mob_props, PID_MOB_SLOTS)?;
            let mut src_umid = None;
            let mut media_id_hint = None;
            for sid in slot_ids {
                let (s_children, s_props) = read_object_props(&cfb, sid, &mut budget)?;
                if media_id_hint.is_none() {
                    media_id_hint = s_props.get_str(PID_SLOT_NAME).filter(|s| !s.is_empty());
                }
                if let Some(seg_name) = s_props.get_str(PID_SLOT_SEGMENT)
                    && let Some(seg_id) = cfb_child(&s_children, &seg_name)
                {
                    let (_, seg_props) = read_object_props(&cfb, seg_id, &mut budget)?;
                    if let Some(uid) = seg_props.get_mob_id(PID_SRC_ID) {
                        src_umid = Some(uid);
                        break;
                    }
                }
            }
            master_mobs.insert(
                mob_umid,
                DecodedMasterMob {
                    name: mob_name,
                    source_mob_id: src_umid,
                    media_id_hint,
                },
            );
        } else if clsid == CLSID_SOURCE_MOB {
            let mut url = None;
            if let Some(desc_name) = mob_props.get_str(PID_SRC_MOB_DESC)
                && let Some(desc_id) = cfb_child(&mob_children, &desc_name)
            {
                let (d_children, d_props) = read_object_props(&cfb, desc_id, &mut budget)?;
                let loc_ids =
                    read_strong_ref_children(&cfb, &d_children, &d_props, PID_ESSENCE_LOCATOR)?;
                for lid in loc_ids {
                    let (_, l_props) = read_object_props(&cfb, lid, &mut budget)?;
                    if let Some(u) = l_props.get_str(PID_NET_LOCATOR_URL)
                        && !u.trim().is_empty()
                    {
                        url = Some(u);
                        break;
                    }
                }
            }
            source_mobs.insert(
                mob_umid,
                DecodedSourceMob {
                    name: mob_name,
                    url,
                },
            );
        }
    }

    let comp_id = comp_mob_ids.first().copied().ok_or_else(|| {
        InterchangeError::new(
            InterchangeFormat::Aaf,
            "AAF ContentStorage contains no CompositionMob",
        )
    })?;
    let (comp_children, comp_props) = read_object_props(&cfb, comp_id, &mut budget)?;
    let comp_name = comp_props
        .get_str(PID_MOB_NAME)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| options.name.clone())
        .unwrap_or_else(|| "Imported AAF".to_owned());
    let slot_ids = read_strong_ref_children(&cfb, &comp_children, &comp_props, PID_MOB_SLOTS)?;

    // Determine timeline edit rate from the first TimelineMobSlot
    let mut detected_fps = sanitize_fps(options.default_fps.unwrap_or(DEFAULT_FPS));
    for &sid in &slot_ids {
        let (_, s_props) = read_object_props(&cfb, sid, &mut budget)?;
        if let Some((num, den)) = s_props.get_rational(PID_SLOT_EDIT_RATE)
            && num > 0
            && den > 0
        {
            let rate = Rate::new(i64::from(num), i64::from(den));
            let f = rate_to_f64(rate);
            if (1.0..=240.0).contains(&f) {
                detected_fps = f;
                break;
            }
        }
    }

    let width = options.default_width.unwrap_or(DEFAULT_WIDTH);
    let height = options.default_height.unwrap_or(DEFAULT_HEIGHT);
    let mut builder = ProjectBuilder::new(comp_name, width, height, detected_fps);
    let mut marker_seq = 1usize;

    for (slot_idx, sid) in slot_ids.into_iter().enumerate() {
        let Some(slot_entry) = cfb.entries.get(sid as usize) else {
            continue;
        };
        let slot_clsid = slot_entry.clsid;
        let (s_children, s_props) = read_object_props(&cfb, sid, &mut budget)?;
        let Some(seg_name) = s_props.get_str(PID_SLOT_SEGMENT) else {
            continue;
        };
        let Some(seg_id) = cfb_child(&s_children, &seg_name) else {
            continue;
        };
        let (seg_children, seg_props) = read_object_props(&cfb, seg_id, &mut budget)?;
        let comp_nodes =
            read_strong_ref_children(&cfb, &seg_children, &seg_props, PID_SEQ_COMPONENTS)?;

        if slot_clsid == CLSID_EVENT_MOB_SLOT {
            for cid in comp_nodes {
                let (_, c_props) = read_object_props(&cfb, cid, &mut budget)?;
                let pos = c_props.get_i64(PID_EVENT_POSITION).unwrap_or(0).max(0);
                let comment = c_props.get_str(PID_EVENT_COMMENT).unwrap_or_default();
                builder.markers.push(TimelineMarker {
                    id: format!("marker-{marker_seq}"),
                    frame: pos,
                    duration: 0,
                    label: comment,
                    color: "#3b82f6".to_owned(),
                    comment: String::new(),
                });
                marker_seq += 1;
            }
            continue;
        }

        if slot_clsid != CLSID_TIMELINE_MOB_SLOT {
            continue;
        }

        let track_id = s_props
            .get_str(PID_SLOT_NAME)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("track-a{}", slot_idx + 1));
        builder.ensure_track(&track_id, 100.0 + slot_idx as f64);

        let slot_fps = s_props
            .get_rational(PID_SLOT_EDIT_RATE)
            .filter(|&(n, d)| n > 0 && d > 0)
            .map(|(n, d)| rate_to_f64(Rate::new(i64::from(n), i64::from(d))))
            .unwrap_or(detected_fps);
        let scale_to_proj = detected_fps / slot_fps;

        let mut cursor = 0i64;
        let mut last_clip_id: Option<String> = None;
        let mut pending_tr: Option<(String, f64, Option<f64>)> = None;

        for cid in comp_nodes {
            let Some(c_entry) = cfb.entries.get(cid as usize) else {
                continue;
            };
            if c_entry.clsid == CLSID_FILLER {
                let (_, f_props) = read_object_props(&cfb, cid, &mut budget)?;
                let len = f_props.get_i64(PID_LENGTH).unwrap_or(0).max(0);
                let proj_len = (len as f64 * scale_to_proj).round() as i64;
                cursor = cursor.saturating_add(proj_len);
                last_clip_id = None;
                pending_tr = None;
                continue;
            }
            if c_entry.clsid == CLSID_TRANSITION {
                let (_, t_props) = read_object_props(&cfb, cid, &mut budget)?;
                let len = t_props.get_i64(PID_LENGTH).unwrap_or(1).max(1);
                let cut_pt = t_props.get_i64(PID_TR_CUT_POINT).unwrap_or(len / 2).max(0);
                let proj_len = (len as f64 * scale_to_proj).round().max(1.0);
                let align = Some((cut_pt as f64 / len as f64).clamp(0.0, 1.0));
                if let Some(left_id) = last_clip_id.clone() {
                    pending_tr = Some((left_id, proj_len, align));
                }
                continue;
            }

            if let Some(decoded) = unwrap_aaf_component(
                &cfb,
                cid,
                slot_fps,
                &track_id,
                0,
                &mut budget,
                &mut warnings,
            )? {
                budget.visit_clip()?;
                let clip_id = builder.next_clip_id("aaf-audio");
                let (media_path, media_hint) = match master_mobs.get(&decoded.source_mob_id) {
                    Some(mm) => {
                        let url = mm
                            .source_mob_id
                            .and_then(|su| source_mobs.get(&su))
                            .and_then(|sm| sm.url.as_deref())
                            .map(file_url_to_path);
                        let hint = mm.media_id_hint.clone().or_else(|| {
                            mm.source_mob_id
                                .and_then(|su| source_mobs.get(&su))
                                .map(|sm| sm.name.clone())
                        });
                        if url.is_none() {
                            warnings.push(InterchangeWarning::warning(
                                "missing_media_reference",
                                Some(track_id.clone()),
                                Some(clip_id.clone()),
                                format!("AAF MasterMob `{}` has no NetworkLocator URL", mm.name),
                            ));
                        }
                        (url, hint)
                    }
                    None => {
                        warnings.push(InterchangeWarning::warning(
                            "missing_media_reference",
                            Some(track_id.clone()),
                            Some(clip_id.clone()),
                            format!("AAF SourceClip on `{track_id}` references missing MasterMob"),
                        ));
                        (None, None)
                    }
                };

                let media_id = match media_path {
                    Some(path) => builder.register_media(&path, media_hint.as_deref()),
                    None => media_hint.unwrap_or_else(|| format!("missing-{clip_id}")),
                };

                let dur_frames = (decoded.length as f64 * scale_to_proj).round().max(1.0) as i64;
                let src_start_frames = (decoded.source_start as f64 * scale_to_proj).max(0.0);

                builder.push_audio_clip(
                    clip_id.clone(),
                    track_id.clone(),
                    media_id,
                    cursor,
                    dur_frames,
                    src_start_frames,
                    Some(detected_fps),
                    decoded.speed,
                    decoded.volume_db,
                    decoded.fade_in_sec,
                    decoded.fade_out_sec,
                );

                if let Some((left_id, tr_dur, align)) = pending_tr.take() {
                    builder.push_transition(
                        "dissolve".to_owned(),
                        track_id.clone(),
                        left_id,
                        clip_id.clone(),
                        tr_dur,
                        align,
                    );
                }

                cursor = cursor.saturating_add(dur_frames);
                last_clip_id = Some(clip_id);
            }
        }
    }

    Ok(InterchangeResult::new(builder.finish(), warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data07_vector_and_set_index_deduplicate_and_cap_quadratic_bomb() {
        // 1. Vector index repeating key `0` 65,536 times deduplicates to a single key.
        let count = 65_536u32;
        let mut bomb_vec = Vec::with_capacity(12 + (count as usize) * 4);
        bomb_vec.extend_from_slice(&count.to_le_bytes());
        bomb_vec.extend_from_slice(&count.to_le_bytes());
        bomb_vec.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        for _ in 0..count {
            bomb_vec.extend_from_slice(&0u32.to_le_bytes());
        }
        let keys = decode_vector_index(&bomb_vec, true).expect("dedup vector index");
        assert_eq!(keys, vec![0]);

        // 2. Set index repeating local_key `0` 1,000 times deduplicates to a single key.
        let set_count = 1_000u32;
        let mut bomb_set = Vec::with_capacity(17 + (set_count as usize) * 40);
        bomb_set.extend_from_slice(&set_count.to_le_bytes());
        bomb_set.extend_from_slice(&set_count.to_le_bytes());
        bomb_set.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        bomb_set.extend_from_slice(&u32::from(PID_MOB_ID).to_le_bytes());
        bomb_set.push(32u8);
        let umid = make_umid(1, 1);
        for _ in 0..set_count {
            bomb_set.extend_from_slice(&0u32.to_le_bytes());
            bomb_set.extend_from_slice(&1u32.to_le_bytes());
            bomb_set.extend_from_slice(&umid);
        }
        let set_keys = decode_set_index(&bomb_set, true).expect("dedup set index");
        assert_eq!(set_keys, vec![0]);

        // 3. Adversarial CFB with 10,000x repeated slot & component keys imports quickly without hang.
        let mut sc = build_source_clip_node(30, make_umid(2, 1), 1, 0);
        sc.name = "Components-1001{0}".to_owned();
        let mut repeat_idx = Vec::with_capacity(12 + 10_000 * 4);
        repeat_idx.extend_from_slice(&10_000u32.to_le_bytes());
        repeat_idx.extend_from_slice(&10_000u32.to_le_bytes());
        repeat_idx.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        for _ in 0..10_000 {
            repeat_idx.extend_from_slice(&0u32.to_le_bytes());
        }
        let mut seq = CfbNode::storage("Segment-4803", CLSID_SEQUENCE);
        let seq_props = vec![
            (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
            (PID_LENGTH, SF_DATA, 30i64.to_le_bytes().to_vec()),
            (
                PID_SEQ_COMPONENTS,
                SF_STRONG_REF_VECTOR,
                encode_utf16le_nul("Components-1001"),
            ),
        ];
        seq.add_child(CfbNode::stream("Components-1001 index", repeat_idx.clone()));
        seq.add_child(sc);
        seq.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&seq_props),
        ));

        let mut slot = CfbNode::storage("Slots-4403{0}", CLSID_TIMELINE_MOB_SLOT);
        let slot_props = vec![
            (PID_SLOT_ID, SF_DATA, 1u32.to_le_bytes().to_vec()),
            (PID_SLOT_NAME, SF_DATA, encode_utf16le_nul("track-a1")),
            (
                PID_SLOT_SEGMENT,
                SF_STRONG_REF,
                encode_utf16le_nul("Segment-4803"),
            ),
            (PID_SLOT_EDIT_RATE, SF_DATA, encode_rational(30, 1)),
        ];
        slot.add_child(seq);
        slot.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&slot_props),
        ));

        let mut comp_mob = CfbNode::storage("", CLSID_COMPOSITION_MOB);
        let comp_props = vec![
            (PID_MOB_ID, SF_DATA, umid.to_vec()),
            (PID_MOB_NAME, SF_DATA, encode_utf16le_nul("BombTest")),
            (
                PID_MOB_SLOTS,
                SF_STRONG_REF_VECTOR,
                encode_utf16le_nul("Slots-4403"),
            ),
        ];
        comp_mob.add_child(CfbNode::stream("Slots-4403 index", repeat_idx));
        comp_mob.add_child(slot);
        comp_mob.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&comp_props),
        ));

        let mut content = CfbNode::storage("Content-3b03", CLSID_CONTENT_STORAGE);
        let mut content_props = Vec::new();
        add_strong_ref_set(
            &mut content,
            &mut content_props,
            PID_CONTENT_MOBS,
            "Mobs-1901",
            PID_MOB_ID,
            32,
            vec![(umid, comp_mob)],
        );
        content.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&content_props),
        ));

        let mut header = CfbNode::storage("Header-2", CLSID_HEADER);
        let hdr_props = vec![
            (
                PID_HDR_BYTE_ORDER,
                SF_DATA,
                0x4949u16.to_le_bytes().to_vec(),
            ),
            (
                PID_HDR_CONTENT,
                SF_STRONG_REF,
                encode_utf16le_nul("Content-3b03"),
            ),
        ];
        header.add_child(content);
        header.add_child(CfbNode::stream(
            "properties",
            encode_properties_stream(&hdr_props),
        ));
        let mut root = CfbNode::storage("Root Entry", CLSID_AAF_ROOT);
        root.add_child(header);
        let bytes = write_cfb(&root).expect("write bomb cfb");

        let started = std::time::Instant::now();
        let imported = import_aaf(&bytes, &InterchangeOptions::default()).expect("import bounded");
        assert!(
            started.elapsed().as_millis() < 1000,
            "bomb AAF took too long: {:?}",
            started.elapsed()
        );
        // Deduplicated to 1 slot x 1 clip!
        assert_eq!(imported.value.project.timeline.audio.len(), 1);
    }

    #[test]
    fn data29_mobs_strong_ref_set_layout_case_insensitive_cfb_and_truncated_stream_rejection() {
        // 1. Exported AAF writes PID_CONTENT_MOBS as SF_STRONG_REF_SET with 17B header + 40B entries.
        let json = r##"{
            "schemaVersion": "2.1",
            "id": "aaf-set",
            "name": "AAF Set",
            "metadata": { "width": 1920, "height": 1080, "fps": 30 },
            "media": { "a1": "/Volumes/SSD/stem.wav" },
            "timeline": {
                "tracks": [{ "id": "ta1", "kind": "audio", "order": 1, "visible": true, "items": [] }],
                "items": [{
                    "id": "c1", "type": "audio", "trackId": "ta1", "mediaId": "a1",
                    "from": 0, "durationInFrames": 30, "sourceStart": 0, "sourceFps": 30, "speed": 1
                }],
                "transitions": [], "keyframes": []
            }
        }"##;
        let project = Project::parse(json).expect("parse");
        let exported = export_aaf(&project, &InterchangeOptions::default()).expect("export aaf");
        let cfb = CfbReader::open(&exported.value).expect("open cfb");
        let mut budget = AafVisitBudget::new();
        let root_children = cfb.children_of(0);
        let hdr_id = cfb_child(&root_children, "HEADER-2").expect("case-insensitive header lookup");
        let (hdr_children, _) = read_object_props(&cfb, hdr_id, &mut budget).expect("hdr props");
        let content_id =
            cfb_child(&hdr_children, "CONTENT-3B03").expect("case-insensitive content lookup");
        let (content_children, content_props) =
            read_object_props(&cfb, content_id, &mut budget).expect("content props");
        assert_eq!(
            content_props.get_form(PID_CONTENT_MOBS),
            Some(SF_STRONG_REF_SET),
            "PID_CONTENT_MOBS must use SF_STRONG_REF_SET (0x003A)"
        );
        let idx_id =
            cfb_child(&content_children, "MOBS-1901 INDEX").expect("case-insensitive index lookup");
        let idx_bytes = cfb.read_stream(idx_id).expect("read mobs set index");
        // 3 mobs: CompositionMob + MasterMob + SourceMob -> 17B header + 3 * 40B = 137B.
        assert_eq!(idx_bytes.len(), 17 + 3 * 40);
        assert_eq!(read_u32_le(&idx_bytes, 0), Some(3));
        assert_eq!(read_u32_le(&idx_bytes, 12), Some(u32::from(PID_MOB_ID)));
        assert_eq!(idx_bytes[16], 32);

        // 2. Mixed-case DAW CFB names (`HEADER-2`, `CONTENT-3B03`, `PROPERTIES`, `MOBS-1901 INDEX`)
        // import cleanly.
        let comp_umid = make_umid(1, 7);
        let mut seq = CfbNode::storage("SEGMENT-4803", CLSID_SEQUENCE);
        let seq_props = vec![
            (PID_DATA_DEF, SF_DATA, AUID_DATA_SOUND.to_vec()),
            (PID_LENGTH, SF_DATA, 30i64.to_le_bytes().to_vec()),
        ];
        seq.add_child(CfbNode::stream(
            "PROPERTIES",
            encode_properties_stream(&seq_props),
        ));
        let mut slot = CfbNode::storage("Slots-4403{0}", CLSID_TIMELINE_MOB_SLOT);
        let slot_props = vec![
            (PID_SLOT_ID, SF_DATA, 1u32.to_le_bytes().to_vec()),
            (PID_SLOT_NAME, SF_DATA, encode_utf16le_nul("StemA")),
            (
                PID_SLOT_SEGMENT,
                SF_STRONG_REF,
                encode_utf16le_nul("Segment-4803"),
            ),
            (PID_SLOT_EDIT_RATE, SF_DATA, encode_rational(30, 1)),
        ];
        slot.add_child(seq);
        slot.add_child(CfbNode::stream(
            "PROPERTIES",
            encode_properties_stream(&slot_props),
        ));
        let mut comp_mob = CfbNode::storage("", CLSID_COMPOSITION_MOB);
        let mut comp_props = vec![
            (PID_MOB_ID, SF_DATA, comp_umid.to_vec()),
            (PID_MOB_NAME, SF_DATA, encode_utf16le_nul("CaseMix")),
        ];
        add_strong_ref_vector(
            &mut comp_mob,
            &mut comp_props,
            PID_MOB_SLOTS,
            "SLOTS-4403",
            vec![slot],
        );
        comp_mob.add_child(CfbNode::stream(
            "PROPERTIES",
            encode_properties_stream(&comp_props),
        ));
        let mut content = CfbNode::storage("CONTENT-3B03", CLSID_CONTENT_STORAGE);
        let mut c_props = Vec::new();
        add_strong_ref_set(
            &mut content,
            &mut c_props,
            PID_CONTENT_MOBS,
            "MOBS-1901",
            PID_MOB_ID,
            32,
            vec![(comp_umid, comp_mob)],
        );
        content.add_child(CfbNode::stream(
            "PROPERTIES",
            encode_properties_stream(&c_props),
        ));
        let mut header = CfbNode::storage("HEADER-2", CLSID_HEADER);
        let h_props = vec![
            (
                PID_HDR_BYTE_ORDER,
                SF_DATA,
                0x4949u16.to_le_bytes().to_vec(),
            ),
            (
                PID_HDR_CONTENT,
                SF_STRONG_REF,
                encode_utf16le_nul("Content-3b03"),
            ),
        ];
        header.add_child(content);
        header.add_child(CfbNode::stream(
            "PROPERTIES",
            encode_properties_stream(&h_props),
        ));
        let mut root = CfbNode::storage("Root Entry", CLSID_AAF_ROOT);
        root.add_child(header);
        let mixed_bytes = write_cfb(&root).expect("write mixed case cfb");
        let imported =
            import_aaf(&mixed_bytes, &InterchangeOptions::default()).expect("import mixed case");
        assert_eq!(imported.value.name, "CaseMix");

        // 3. Stream with declared size larger than its FAT chain is rejected (not silently truncated)
        // and does not pre-allocate beyond file size.
        let mut trunc_cfb = CfbReader::open(&exported.value).expect("reopen cfb");
        let stream_entry_id = trunc_cfb
            .entries
            .iter()
            .position(|e| e.obj_type == 2 && e.stream_size > 0)
            .expect("has stream");
        // Inflate declared stream_size to 30 MiB (far larger than FAT chain & file size).
        trunc_cfb.entries[stream_entry_id].stream_size = 30 * 1024 * 1024;
        let err = trunc_cfb
            .read_stream(stream_entry_id as u32)
            .expect_err("truncated FAT chain must return Err");
        assert!(err.message.contains("truncated"), "unexpected err: {err}");
    }
}
