//! P2 S2 gate: the dependency record of a `VerifiedRevision` (`call_edges`) equals
//! the user-call structure of its SIR, and is immutable with the revision.
#![forbid(unsafe_code)]
use golda::ast::*;
use golda::verified::VerifiedRevision;

/// Independent oracle: callees of `f`, read from the Debug rendering of its body,
/// which spells every user call as `Call { func_name: "<callee>", .. }`.
fn oracle_callees(f: &SirFunc) -> Vec<String> {
    let dbg = format!("{:?}", f.body);
    let key = "Call { func_name: \"";
    let mut out = Vec::new();
    let mut rest = dbg.as_str();
    while let Some(i) = rest.find(key) {
        rest = &rest[i + key.len()..];
        let end = rest.find('"').expect("closing quote");
        out.push(rest[..end].to_string());
        rest = &rest[end..];
    }
    out.sort();
    out.dedup();
    out
}

fn check_matches_sir(rev: &VerifiedRevision) -> Vec<(String, String)> {
    let edges = rev.call_edges();
    assert!(edges.windows(2).all(|w| w[0] < w[1]), "edges must be sorted and unique");
    for (caller, callee) in edges {
        assert!(rev.program().funcs.iter().any(|f| &f.name == caller), "unknown caller {caller}");
        assert!(rev.program().funcs.iter().any(|f| &f.name == callee), "unknown callee {callee}");
    }
    for f in &rev.program().funcs {
        let want = oracle_callees(f);
        let got: Vec<String> = edges.iter().filter(|(c, _)| c == &f.name).map(|(_, e)| e.clone()).collect();
        assert_eq!(got, want, "call edges of `{}` disagree with its SIR", f.name);
    }
    edges.to_vec()
}

fn revision(src: &str, tier: OptTier) -> VerifiedRevision {
    let prog = golda::compile_to_sir_with_tier(src, tier).expect("source compiles");
    VerifiedRevision::new(prog).expect("verifies")
}

/// Calls whose arguments are runtime values (the loop counter): they survive as
/// Call nodes in the SIR. Constant-argument calls are folded by the frontend.
const NESTED: &str = "fn g(x:int)->int{return x+1}\nfn h(x:int)->int{return x*2}\nfn sq(x:int)->int{return x*x}\nfn main()->int{\nlet mut s=0\nlet mut i=0\nwhile i<5 {\nif g(i)>0 {s=s+h(g(i))}\ns=s+sq(i)\ni=i+1\n}\nreturn s\n}\n";

fn e(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[test]
fn chain_edges_are_exact_at_o0() {
    // Runtime arguments (loop counter): calls with constant arguments are
    // evaluated by the frontend and leave no Call node in the SIR.
    let src = "fn f2(n:int)->int{return n+2}\nfn f1(n:int)->int{return f2(n)+1}\nfn main()->int{let mut s=0\nlet mut i=0\nwhile i<2 {s=s+f1(i)\ni=i+1\n}\nreturn s}\n";
    assert_eq!(check_matches_sir(&revision(src, OptTier::O0)), vec![e("f1", "f2"), e("main", "f1")]);
}

#[test]
fn nested_calls_in_conditions_loops_and_arguments_are_all_recorded() {
    let src = NESTED;
    assert_eq!(
        check_matches_sir(&revision(src, OptTier::O0)),
        vec![e("main", "g"), e("main", "h"), e("main", "sq")]
    );
}

#[test]
fn edges_match_sir_at_o2_on_harness_and_eager_lazy_programs() {
    let root = env!("CARGO_MANIFEST_DIR");
    for t in ["fib", "sort", "search", "arx"] {
        let src = std::fs::read_to_string(format!("{root}/benchmarks/o2_harness/tasks/{t}/golda.gld")).unwrap();
        let _ = check_matches_sir(&revision(&src, OptTier::O2));
    }
    let ct = "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn seed(x: int) -> int { return @add(2, x) }\nfn lazy(x: int) -> int { return @add(2, x) }\nfn main() -> int { return seed(3) * 100 + lazy(4) }\n";
    let _ = check_matches_sir(&revision(ct, OptTier::O2));
}

#[test]
fn committed_edit_recomputes_edges_and_leaves_the_baseline_untouched() {
    let src = NESTED;
    let base = revision(src, OptTier::O0);
    let before = base.call_edges().to_vec();
    assert!(before.iter().any(|(c, _)| c == "main"));

    let mut tx = base.edit();
    let main_id = base.function_id("main").expect("main");
    let main = tx.function_mut(&main_id).expect("main handle");
    main.body = vec![SirStmt::Return(Some(SirExpr::Int(0)))];
    let next = tx.commit().expect("edit verifies");

    assert!(next.call_edges().iter().all(|(c, _)| c != "main"), "committed edit must drop main's calls");
    assert_eq!(base.call_edges(), before.as_slice(), "baseline revision must not change");
    let _ = check_matches_sir(&next);
}
