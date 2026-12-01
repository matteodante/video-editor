//! Effects against 0.1.11's own answers (`tests/fixtures/effects-0.1.11.json`, made by `v2/tools/effect-fixture.mjs`
//! running each effect's `packUniforms` and `planEffectPasses`): every uniform word equal to its bits, every chain cut
//! into the same passes, each batch's header and operations where its shader reads them.

use editor_core::effects::{BATCH_UNIFORM_SIZE, Effect, Param, Pass, passes, uniforms};
use serde_json::Value;
use std::collections::BTreeMap;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/effects-0.1.11.json")).expect("fixture JSON")
}

fn params(v: &Value) -> BTreeMap<String, Param> {
    v.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    let p = match v {
                        Value::Bool(b) => Param::Bool(*b),
                        Value::String(s) => Param::Text(s.clone()),
                        v => Param::Number(v.as_f64().expect("a number")),
                    };
                    (k.clone(), p)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn uniforms_equal_0_1_11() {
    let fx = fixture();
    let mut checked = 0;
    for case in fx["uniforms"].as_array().expect("uniforms") {
        let id = case["id"].as_str().unwrap();
        let set = case["params"].as_str().unwrap();
        let p = if set == "none" {
            BTreeMap::new()
        } else {
            params(&fx["paramSets"][id][set])
        };
        let effect = Effect {
            id: String::new(),
            kind: id.to_owned(),
            params: p,
        };
        let got = uniforms(
            &effect,
            case["width"].as_f64().unwrap(),
            case["height"].as_f64().unwrap(),
            case["time"].as_f64().unwrap(),
        )
        .unwrap_or_else(|| panic!("v2 draws {id}"));
        let want: Option<Vec<u32>> = case["values"].as_array().map(|a| {
            a.iter()
                .map(|v| (v.as_f64().unwrap() as f32).to_bits())
                .collect()
        });
        assert_eq!(
            got.map(|g| g.iter().map(|v| v.to_bits()).collect::<Vec<_>>()),
            want,
            "{case}"
        );
        checked += 1;
    }
    assert!(checked >= 300, "{checked} packings");
}

#[test]
fn chains_are_cut_into_0_1_11_s_passes() {
    let fx = fixture();
    assert_eq!(
        fx["batchUniformSize"].as_u64().unwrap() as usize,
        BATCH_UNIFORM_SIZE
    );
    let kinds = fx["kinds"].as_object().unwrap();
    for plan in fx["plans"].as_array().expect("plans") {
        let effects: Vec<Effect> = plan["chain"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| Effect {
                id: String::new(),
                kind: t.as_str().unwrap().to_owned(),
                params: BTreeMap::new(),
            })
            .collect();
        let got = passes(&effects, 320.0, 180.0, 0.0).expect("every effect drawn");
        let want = plan["passes"].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "{plan}");
        for (g, w) in got.iter().zip(want) {
            match (g, w.get("batch"), w.get("single")) {
                (Pass::Batch { uniforms }, Some(batch), None) => {
                    let batch = batch.as_array().unwrap();
                    let count = u32::from_le_bytes(uniforms[0..4].try_into().unwrap());
                    assert_eq!(count as usize, batch.len(), "{plan}");
                    for (op, t) in batch.iter().enumerate() {
                        let at = 16 + op * 48;
                        let kind = u32::from_le_bytes(uniforms[at..at + 4].try_into().unwrap());
                        assert_eq!(
                            u64::from(kind),
                            kinds[t.as_str().unwrap()].as_u64().unwrap(),
                            "{plan}"
                        );
                    }
                }
                (Pass::Single { kind, .. }, None, Some(single)) => {
                    assert_eq!(kind, single.as_str().unwrap(), "{plan}")
                }
                _ => panic!("{plan}: {g:?} against {w}"),
            }
        }
    }
}
