#![forbid(unsafe_code)]
//! TEMPORARY R1 slice-3 (C2) measurement probe (removed by cleanup before merge).
//! Runtime-nested inputs (unary chain, left-assoc add chain, nested ifs, nested
//! parens, nested calls) across depth boundaries. Prints one line per case:
//! C2M <family> N=<n> sir=<...> O0=<...> O2=<...> ref=<...>

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate, Value};


fn short(e: &str) -> String {
    let clean: String = e.replace('\u{1b}', "");
    let mut out = String::new();
    // strip "[NNm" SGR residue
    let mut chars = clean.chars().peekable();
    let mut buf = String::new();
    while let Some(c) = chars.next() {
        buf.push(c);
    }
    for line in buf.lines() {
        let t = line.trim();
        if !t.is_empty() {
            out = t.to_string();
            break;
        }
    }
    let mut s: String = out.chars().take(120).collect();
    s = s.replace("[31;1m", "").replace("[0m", "").replace("[1m", "");
    s
}

fn native(src: &str, tag: &str, tier: OptTier) -> String {
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let src_path = dir.join(format!("c2p_{tag}_{pid}.gld"));
    let bin_path = dir.join(format!("c2p_{tag}_{pid}.bin"));
    std::fs::write(&src_path, src).expect("write");
    if let Err(e) = golda::compile_file_to_path_with_options(
        &src_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    ) {
        let _ = std::fs::remove_file(&src_path);
        return format!("CERR {}", short(&e.to_string()));
    }
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bin_path).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return format!("RUNERR {e}"),
        }
    };
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    let first = String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").to_string();
    format!("RUN {first}")
}

fn reference_main(src: &str) -> String {
    let p = match golda::compile_to_sir_with_tier(src, OptTier::O0) {
        Ok(p) => p,
        Err(e) => return format!("CERR {}", short(&e)),
    };
    let mut fuel = 5_000_000usize;
    match evaluate(&p, "f", &[], &mut fuel) {
        Ok(Value::Int(i)) => format!("VAL {i}"),
        Ok(other) => format!("VAL {other:?}"),
        Err(e) => format!("ERR {e:?}"),
    }
}

fn sir_column(src: &str) -> String {
    match golda::compile_to_sir_with_tier(src, OptTier::O0) {
        Ok(_) => "OK".to_string(),
        Err(e) => format!("ERR {}", short(&e)),
    }
}

fn measure(family: &str, n: usize, src: &str) {
    let tag = format!("{family}_{n}");
    let sir = sir_column(src);
    let o0 = native(src, &format!("{tag}_o0"), OptTier::O0);
    let o2 = native(src, &format!("{tag}_o2"), OptTier::O2);
    let r = reference_main(src);
    println!("C2M {family} N={n} sir={sir} | O0={o0} | O2={o2} | ref={r}");
}

fn unary_chain(n: usize) -> String {
    format!(
        "fn f() -> int {{\n    return {}black_box(1)\n}}\nfn main() {{ println(f()) }}\n",
        "- ".repeat(n)
    )
}

fn add_chain(n: usize) -> String {
    let mut terms = Vec::with_capacity(n);
    for _ in 0..n {
        terms.push("x");
    }
    format!(
        "fn f() -> int {{\n    let x: int = black_box(1)\n    return {}\n}}\nfn main() {{ println(f()) }}\n",
        terms.join(" + ")
    )
}

fn nested_if(n: usize) -> String {
    format!(
        "fn f() -> int {{\n    let x: int = black_box(1)\n{}    return x\n{}    return 0\n}}\nfn main() {{ println(f()) }}\n",
        "    if x == 1 {\n".repeat(n),
        "    }\n".repeat(n)
    )
}

fn nested_parens(n: usize) -> String {
    format!(
        "fn f() -> int {{\n    let x: int = black_box(1)\n    return {}x{}\n}}\nfn main() {{ println(f()) }}\n",
        "(".repeat(n),
        ")".repeat(n)
    )
}

fn nested_calls(n: usize) -> String {
    format!(
        "fn id(v: int) -> int {{\n    return v\n}}\nfn f() -> int {{\n    let x: int = black_box(1)\n    return {}x{}\n}}\nfn main() {{ println(f()) }}\n",
        "id(".repeat(n),
        ")".repeat(n)
    )
}

#[test]
fn c2_depth_measurement() {
    // 8 MiB stack, like the CLI main thread (test threads default to 2 MiB).
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(run_all)
        .expect("spawn")
        .join()
        .expect("measurement thread");
}

fn run_all() {
    type Gen = fn(usize) -> String;
    let families: [(&str, Gen); 5] = [
        ("unary", unary_chain),
        ("add_chain", add_chain),
        ("nested_if", nested_if),
        ("parens", nested_parens),
        ("calls", nested_calls),
    ];
    for (name, gen) in families {
        for n in (250..=260).chain(508..=514) {
            let src = gen(n);
            measure(name, n, &src);
        }
    }
    let _ = Value::Void;
}
