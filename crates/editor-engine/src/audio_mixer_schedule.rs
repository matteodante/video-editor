use editor_core::audio::AudioPlan;
use editor_core::audio::mixer::MixStrip;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::path::PathBuf;

pub(super) fn pair_mut<T>(slice: &mut [T], a: usize, b: usize) -> Option<(&mut T, &mut T)> {
    if a == b || a >= slice.len() || b >= slice.len() {
        return None;
    }
    if a < b {
        let (left, right) = slice.split_at_mut(b);
        Some((&mut left[a], &mut right[0]))
    } else {
        let (left, right) = slice.split_at_mut(a);
        Some((&mut right[0], &mut left[b]))
    }
}

fn can_reach(adj: &[Vec<usize>], start: usize, goal: usize) -> bool {
    let mut visited = vec![false; adj.len()];
    let mut stack = vec![start];
    visited[start] = true;
    while let Some(node) = stack.pop() {
        if node == goal {
            return true;
        }
        for &next in &adj[node] {
            if !visited[next] {
                visited[next] = true;
                stack.push(next);
            }
        }
    }
    false
}

pub(super) fn build_strip_schedule(
    strips: &[MixStrip],
    order: &mut Vec<usize>,
    effective_sidechain: &mut Vec<Option<usize>>,
) {
    let n = strips.len();
    order.clear();
    effective_sidechain.clear();
    effective_sidechain.resize(n, None);
    if n == 0 {
        return;
    }

    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (u, strip) in strips.iter().enumerate() {
        if let Some(v) = strip.output
            && v < n
            && v != u
            && !adj[u].contains(&v)
        {
            adj[u].push(v);
        }
        for send in &strip.sends {
            let v = send.target;
            if v < n && v != u && !adj[u].contains(&v) {
                adj[u].push(v);
            }
        }
    }

    for (v, strip) in strips.iter().enumerate() {
        if let Some(u) = strip.sidechain_source
            && u < n
            && u != v
            && !can_reach(&adj, v, u)
        {
            effective_sidechain[v] = Some(u);
            if !adj[u].contains(&v) {
                adj[u].push(v);
            }
        }
    }

    let mut indegree = vec![0usize; n];
    for edges in &adj {
        for &v in edges {
            indegree[v] += 1;
        }
    }

    let mut ready = BinaryHeap::new();
    for (i, &deg) in indegree.iter().enumerate() {
        if deg == 0 {
            ready.push(Reverse(i));
        }
    }

    order.reserve(n.saturating_sub(order.capacity()));
    while let Some(Reverse(u)) = ready.pop() {
        order.push(u);
        for &v in &adj[u] {
            indegree[v] -= 1;
            if indegree[v] == 0 {
                ready.push(Reverse(v));
            }
        }
    }

    if order.len() < n {
        for i in 0..n {
            if !order.contains(&i) {
                order.push(i);
            }
        }
    }
}

pub(super) fn resolve_paths_into(
    files: &HashMap<String, PathBuf>,
    plan: &AudioPlan,
    paths: &mut Vec<PathBuf>,
    path_of: &mut Vec<Option<usize>>,
) {
    paths.clear();
    path_of.clear();
    path_of.reserve(plan.clips.len().saturating_sub(path_of.capacity()));
    for c in &plan.clips {
        let resolved = files
            .get(&c.media_id)
            .map(|p| match paths.iter().position(|q| q == p) {
                Some(i) => i,
                None => {
                    paths.push(p.clone());
                    paths.len() - 1
                }
            });
        path_of.push(resolved);
    }
}

pub(super) fn peak_overlap_with(plan: &AudioPlan, edges: &mut Vec<(i64, i32)>) -> usize {
    edges.clear();
    let needed = plan.clips.len() * 2;
    if edges.capacity() < needed {
        edges.reserve(needed - edges.capacity());
    }
    for c in plan.clips.iter().filter(|c| !c.muted) {
        let (a, b) = c.span(plan.rate);
        edges.push((a, 1));
        edges.push((b, -1));
    }
    edges.sort_unstable();
    let (mut now, mut peak) = (0i32, 0i32);
    for &(_, d) in edges.iter() {
        now += d;
        peak = peak.max(now);
    }
    peak.max(0) as usize
}
