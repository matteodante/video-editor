use super::*;

#[kani::proof]
fn verify_dag_cycle_detection() {
    let a: usize = kani::any();
    let b: usize = kani::any();
    kani::assume(a < 4 && b < 4);
    let mut nodes = Vec::new();
    for i in 0..4 {
        let mut deps = Vec::new();
        if i == a {
            deps.push(RenderNodeId(b));
        }
        if i == b {
            deps.push(RenderNodeId(a));
        }
        nodes.push(RenderNode {
            id: RenderNodeId(i),
            kind: RenderNodeKind::Output {
                comp_id: None,
                inputs: deps.clone(),
                canvas: (64, 64),
            },
            deps,
            hash: ContentHash([i as u8; 32]),
            cacheable: false,
        });
    }
    let graph = RenderGraph {
        nodes,
        root: Some(RenderNodeId(0)),
        canvas: (64, 64),
        format_tag: 1,
    };
    assert_eq!(graph.validate(), Err(RenderGraphError::CycleDetected));
}

#[kani::proof]
fn verify_topological_order() {
    let edge_01: bool = kani::any();
    let edge_12: bool = kani::any();
    let edge_02: bool = kani::any();
    let deps0 = Vec::new();
    let mut deps1 = Vec::new();
    let mut deps2 = Vec::new();
    if edge_01 {
        deps1.push(RenderNodeId(0));
    }
    if edge_12 {
        deps2.push(RenderNodeId(1));
    }
    if edge_02 {
        deps2.push(RenderNodeId(0));
    }
    let graph = RenderGraph {
        nodes: vec![
            RenderNode {
                id: RenderNodeId(0),
                kind: RenderNodeKind::Output {
                    comp_id: None,
                    inputs: deps0.clone(),
                    canvas: (32, 32),
                },
                deps: deps0,
                hash: ContentHash([0; 32]),
                cacheable: false,
            },
            RenderNode {
                id: RenderNodeId(1),
                kind: RenderNodeKind::Output {
                    comp_id: None,
                    inputs: deps1.clone(),
                    canvas: (32, 32),
                },
                deps: deps1,
                hash: ContentHash([1; 32]),
                cacheable: false,
            },
            RenderNode {
                id: RenderNodeId(2),
                kind: RenderNodeKind::Output {
                    comp_id: None,
                    inputs: deps2.clone(),
                    canvas: (32, 32),
                },
                deps: deps2,
                hash: ContentHash([2; 32]),
                cacheable: false,
            },
        ],
        root: Some(RenderNodeId(2)),
        canvas: (32, 32),
        format_tag: 1,
    };
    let order = graph.validate().expect("acyclic 3-node DAG");
    assert_eq!(order.len(), 3);
}
