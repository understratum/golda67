#![forbid(unsafe_code)]
//! TEMP measurement: which construct makes reference_eval / oracle_vm return Unsupported.
use golda::ast::OptTier;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::evaluate;

const CASES: &[(&str, &str, &str)] = &[
    ("struct_new_return_field", "struct S { ok: bool, value: int }\nfn mk(a: int) -> S {\n    return new S { ok: true, value: a }\n}\nfn t() -> bool {\n    let r = mk(@black_box(1))\n    return r.ok\n}\n", "t"),
    ("struct_no_blackbox", "struct S { ok: bool, value: int }\nfn mk(a: int) -> S {\n    return new S { ok: true, value: a }\n}\nfn t() -> bool {\n    let r = mk(1)\n    return r.ok\n}\n", "t"),
    ("int_div_guard_plain", "fn g(a: int, b: int) -> int {\n    if b == 0 {\n        return 0\n    }\n    if b > 0 {\n        return a / b\n    }\n    return 0\n}\nfn t() -> int {\n    return g(7, 2)\n}\n", "t"),
    ("int_div_branch_neg", "fn g(a: int, b: int) -> int {\n    if b < -1 {\n        return a / b\n    }\n    return 0\n}\nfn t() -> int {\n    return g(7, -2)\n}\n", "t"),
    ("struct_div_return", "struct C { ok: bool, value: int }\nfn g(a: int, b: int) -> C {\n    if b > 0 {\n        return new C { ok: true, value: a / b }\n    }\n    return new C { ok: false, value: 0 }\n}\nfn t() -> bool {\n    let r = g(7, 2)\n    return r.ok\n}\n", "t"),
];

fn run() {
    for (label, body, _) in CASES {
        let src = format!("{body}fn main() {{\n    println(t())\n}}\n");
        let p = match golda::compile_to_sir_with_tier(&src, OptTier::O0) {
            Ok(p) => p,
            Err(e) => { println!("R2PROBE {label} sir=ERR[{}]", e.replace('\u{1b}', "").lines().find(|l| l.contains("error")).unwrap_or("")); continue; }
        };
        let mut fuel = 1_000_000usize;
        let r = evaluate(&p, "t", &[], &mut fuel);
        let o = match PreparedProgram::new(&p) {
            Ok(vm) => { let mut f = 1_000_000usize; let mut s = Scratch::default(); format!("{:?}", vm.execute("t", &[], &mut f, &mut s)) }
            Err(e) => format!("PREP_ERR {e:?}"),
        };
        println!("R2PROBE {label} ref={r:?} oracle={o}");
    }
}

#[test]
fn r2_core_ref_probe() {
    std::thread::Builder::new().stack_size(8 << 20).spawn(run).expect("spawn").join().expect("join");
}
