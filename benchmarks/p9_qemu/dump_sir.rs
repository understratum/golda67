// P9 diagnostic (copied to examples/p9_dump_sir.rs on CI only by run_probe.sh).
// Prints the O0 SIR of every function in a .gld file, one Debug line per function.
fn main() {
    let path = std::env::args().nth(1).expect("usage: p9_dump_sir <file.gld>");
    let src = std::fs::read_to_string(&path).expect("read source");
    let program = golda::compile_to_sir_with_tier(&src, golda::ast::OptTier::O0).expect("compile to SIR");
    for f in &program.funcs {
        println!("FUNC {}", f.name);
        println!("  params={:?}", f.params);
        println!("  locals={:?}", f.locals);
        println!("  body={:?}", f.body);
    }
}
