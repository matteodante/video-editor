fn luminance(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

struct PixelSortHqParams {
  low: f32, high: f32, vertical: f32, descending: f32,
  width: f32, height: f32, _p0: f32, _p1: f32,
};
@group(0) @binding(0) var inputTex: texture_2d<f32>;
@group(0) @binding(1) var outputTex: texture_storage_2d<rgba16float, write>; // float32: @group(0) @binding(1) var outputTex: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var<uniform> params: PixelSortHqParams;

const WG_SIZE: u32 = 256u;
const BITONIC_MAX: i32 = 1024;
const LOCAL_MAX: i32 = 32;
const MAX_WORDS: u32 = 512u;
const MAX_AXIS: i32 = 16384;
const SENTINEL_IDX: u32 = 0xFFFFFFFFu;

var<workgroup> s_lum: array<f32, 1024>;
var<workgroup> s_idx: array<u32, 1024>;
var<workgroup> s_band: array<u32, 512>;
var<workgroup> s_seg_s: array<u32, 512>;
var<workgroup> s_seg_e: array<u32, 512>;
var<workgroup> s_seg_count: atomic<u32>;
var<workgroup> s_u_count: u32;
var<workgroup> s_u_s: u32;
var<workgroup> s_u_e: u32;

fn psInBand(l: f32) -> bool {
  return l >= params.low && l <= params.high;
}

fn psCoord(pos: i32, perp: i32, vertical: bool) -> vec2i {
  return select(vec2i(pos, perp), vec2i(perp, pos), vertical);
}

fn psLumAt(pos: i32, perp: i32, vertical: bool) -> f32 {
  return luminance(textureLoad(inputTex, psCoord(pos, perp, vertical), 0).rgb);
}

fn psLess(la: f32, ia: u32, lb: f32, ib: u32) -> bool {
  if (ia == SENTINEL_IDX) { return false; }
  if (ib == SENTINEL_IDX) { return true; }
  return la < lb || (la == lb && ia < ib);
}

fn nextPow2(n: u32) -> u32 {
  var p = 1u;
  loop {
    if (p >= n) { break; }
    p = p << 1u;
  }
  return max(p, 2u);
}

fn sortLocalSegment(s: i32, e: i32, perp: i32, vertical: bool, descending: bool) {
  let segLen = e - s + 1;
  var locLum: array<f32, 32>;
  var locIdx: array<u32, 32>;
  for (var i = 0; i < segLen; i = i + 1) {
    let p = s + i;
    let l = psLumAt(p, perp, vertical);
    var j = i;
    loop {
      if (j <= 0 || locLum[j - 1] <= l) { break; }
      locLum[j] = locLum[j - 1];
      locIdx[j] = locIdx[j - 1];
      j = j - 1;
    }
    locLum[j] = l;
    locIdx[j] = u32(p);
  }
  for (var i = 0; i < segLen; i = i + 1) {
    let dst = select(s + i, e - i, descending);
    let col = textureLoad(inputTex, psCoord(i32(locIdx[i]), perp, vertical), 0);
    textureStore(outputTex, psCoord(dst, perp, vertical), col);
  }
}

@compute @workgroup_size(256, 1, 1)
fn pixelSortHqMain(
  @builtin(workgroup_id) wg_id: vec3u,
  @builtin(local_invocation_id) lid: vec3u,
) {
  let W = i32(params.width);
  let H = i32(params.height);
  let vertical = params.vertical > 0.5;
  let descending = params.descending > 0.5;
  let axisLen = min(select(W, H, vertical), MAX_AXIS);
  let perpLen = select(H, W, vertical);
  let perp = i32(wg_id.x);
  if (perp >= perpLen || axisLen <= 0) { return; }

  let tid = lid.x;
  let numWords = min(u32((axisLen + 31) / 32), MAX_WORDS);

  if (tid == 0u) {
    atomicStore(&s_seg_count, 0u);
  }

  // Pass 1: classify each pixel into the band bitmask; write out-of-band pixels directly.
  var wIdx = tid;
  loop {
    if (wIdx >= numWords) { break; }
    var mask = 0u;
    let basePos = i32(wIdx * 32u);
    let endK = min(32, axisLen - basePos);
    for (var k = 0; k < endK; k = k + 1) {
      let p = basePos + k;
      let c = textureLoad(inputTex, psCoord(p, perp, vertical), 0);
      if (psInBand(luminance(c.rgb))) {
        mask = mask | (1u << u32(k));
      } else {
        textureStore(outputTex, psCoord(p, perp, vertical), c);
      }
    }
    s_band[wIdx] = mask;
    wIdx = wIdx + WG_SIZE;
  }
  workgroupBarrier();

  // Pass 2: detect segment starts in parallel; sort short segments locally and queue long ones.
  wIdx = tid;
  loop {
    if (wIdx >= numWords) { break; }
    let curMask = s_band[wIdx];
    if (curMask != 0u) {
      var prevBit = 0u;
      if (wIdx > 0u) {
        prevBit = (s_band[wIdx - 1u] >> 31u) & 1u;
      }
      var starts = curMask & (~((curMask << 1u) | prevBit));
      loop {
        if (starts == 0u) { break; }
        let bit = countTrailingZeros(starts);
        starts = starts & (starts - 1u);
        let s = i32(wIdx * 32u + bit);
        var e = s;
        var cw = u32(s) >> 5u;
        var cb = u32(s) & 31u;
        loop {
          let rem = s_band[cw] >> cb;
          let ones = countTrailingZeros(~rem);
          let avail = min(32u - cb, u32(axisLen) - (cw * 32u + cb));
          let take = min(ones, avail);
          e = i32(cw * 32u + cb + take) - 1;
          if (take < 32u - cb || cw * 32u + cb + take >= u32(axisLen)) {
            break;
          }
          cw = cw + 1u;
          cb = 0u;
        }
        let segLen = e - s + 1;
        if (segLen == 1) {
          let col = textureLoad(inputTex, psCoord(s, perp, vertical), 0);
          textureStore(outputTex, psCoord(s, perp, vertical), col);
        } else if (segLen <= LOCAL_MAX) {
          sortLocalSegment(s, e, perp, vertical, descending);
        } else {
          let slot = atomicAdd(&s_seg_count, 1u);
          if (slot < MAX_WORDS) {
            s_seg_s[slot] = u32(s);
            s_seg_e[slot] = u32(e);
          }
        }
      }
    }
    wIdx = wIdx + WG_SIZE;
  }
  workgroupBarrier();

  if (tid == 0u) {
    s_u_count = min(atomicLoad(&s_seg_count), MAX_WORDS);
  }
  let totalSegs = workgroupUniformLoad(&s_u_count);

  // Pass 3: cooperatively sort every long segment (> 32 px).
  for (var seg = 0u; seg < totalSegs; seg = seg + 1u) {
    if (tid == 0u) {
      s_u_s = s_seg_s[seg];
      s_u_e = s_seg_e[seg];
    }
    let s = i32(workgroupUniformLoad(&s_u_s));
    let e = i32(workgroupUniformLoad(&s_u_e));
    let segLen = e - s + 1;

    if (segLen <= BITONIC_MAX) {
      let P = nextPow2(u32(segLen));
      var i = tid;
      loop {
        if (i >= P) { break; }
        if (i < u32(segLen)) {
          s_lum[i] = psLumAt(s + i32(i), perp, vertical);
          s_idx[i] = u32(s) + i;
        } else {
          s_lum[i] = 0.0;
          s_idx[i] = SENTINEL_IDX;
        }
        i = i + WG_SIZE;
      }
      workgroupBarrier();

      let halfP = P >> 1u;
      var k = 2u;
      loop {
        if (k > P) { break; }
        var j = k >> 1u;
        loop {
          if (j == 0u) { break; }
          var pair = tid;
          loop {
            if (pair >= halfP) { break; }
            let block = pair / j;
            let offset = pair - block * j;
            let a = block * (j * 2u) + offset;
            let b = a + j;
            let asc = (a & k) == 0u;
            let la = s_lum[a];
            let ia = s_idx[a];
            let lb = s_lum[b];
            let ib = s_idx[b];
            let wantSwap = select(psLess(la, ia, lb, ib), psLess(lb, ib, la, ia), asc);
            if (wantSwap) {
              s_lum[a] = lb;
              s_idx[a] = ib;
              s_lum[b] = la;
              s_idx[b] = ia;
            }
            pair = pair + WG_SIZE;
          }
          workgroupBarrier();
          j = j >> 1u;
        }
        k = k << 1u;
      }

      i = tid;
      loop {
        if (i >= u32(segLen)) { break; }
        let dst = select(s + i32(i), e - i32(i), descending);
        let col = textureLoad(inputTex, psCoord(i32(s_idx[i]), perp, vertical), 0);
        textureStore(outputTex, psCoord(dst, perp, vertical), col);
        i = i + WG_SIZE;
      }
      workgroupBarrier();
    } else {
      // Segments > 1024 px: tiled shared-memory rank (1024-wide cooperative tile cache).
      let numBatches = (u32(segLen) + WG_SIZE - 1u) / WG_SIZE;
      for (var batch = 0u; batch < numBatches; batch = batch + 1u) {
        let localI = batch * WG_SIZE + tid;
        let inRange = localI < u32(segLen);
        let pos = s + i32(localI);
        var selfColor = vec4f(0.0);
        var selfLum = 0.0;
        if (inRange) {
          selfColor = textureLoad(inputTex, psCoord(pos, perp, vertical), 0);
          selfLum = luminance(selfColor.rgb);
        }
        var rank = 0;
        var tileStart = s;
        loop {
          if (tileStart > e) { break; }
          let tileLen = min(BITONIC_MAX, e - tileStart + 1);
          var t = tid;
          loop {
            if (t >= u32(tileLen)) { break; }
            s_lum[t] = psLumAt(tileStart + i32(t), perp, vertical);
            t = t + WG_SIZE;
          }
          workgroupBarrier();
          if (inRange) {
            for (var j = 0; j < tileLen; j = j + 1) {
              let idx = tileStart + j;
              if (idx == pos) { continue; }
              let li = s_lum[j];
              if (li < selfLum || (li == selfLum && idx < pos)) {
                rank = rank + 1;
              }
            }
          }
          workgroupBarrier();
          tileStart = tileStart + BITONIC_MAX;
        }
        if (inRange) {
          let dst = select(s + rank, e - rank, descending);
          textureStore(outputTex, psCoord(dst, perp, vertical), selfColor);
        }
      }
    }
  }
}
