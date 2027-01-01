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


fn code_of(e: &str) -> String {
    if let Some(i) = e.find("error[E") {
        return e[i + 6..].chars().take(5).collect();
    }
    e.chars().take(40).collect()
}

fn expected(family: &str, n: usize) -> i64 {
    match family {
        "unary" => if n % 2 == 0 { 1 } else { -1 },
        "add_chain" => n as i64,
        _ => 1,
    }
}

/// One label per (N, column): sir / O0 / ref.  Columns are only evaluated when
/// the previous column succeeded, so a compile failure is not re-measured.
fn labels(family: &str, n: usize, src: &str) -> (String, String, String) {
    let sir = match golda::compile_to_sir_with_tier(src, OptTier::O0) {
        Ok(_) => "OK".to_string(),
        Err(e) => format!("E:{}", code_of(&short(&e))),
    };
    if sir != "OK" {
        return (sir, "-".into(), "-".into());
    }
    let o0 = {
        let r = native(src, &format!("{family}_{n}_o0"), OptTier::O0);
        if let Some(v) = r.strip_prefix("RUN ") {
            if v.trim() == expected(family, n).to_string() { "RUN:ok".into() }
            else { format!("RUN:WRONG({})", v.trim()) }
        } else {
            format!("E:{}", code_of(&r))
        }
    };
    let rf = {
        let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("sir");
        let mut fuel = 5_000_000usize;
        match evaluate(&p, "f", &[], &mut fuel) {
            Ok(Value::Int(i)) if i == expected(family, n) => "VAL:ok".to_string(),
            Ok(Value::Int(i)) => format!("VAL:WRONG({i})"),
            Ok(other) => format!("VAL:{other:?}"),
            Err(e) => format!("ERR:{e:?}"),
        }
    };
    (sir, o0, rf)
}

fn compress(col: &[(usize, String)]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < col.len() {
        let start = col[i].0;
        let label = col[i].1.clone();
        let mut j = i;
        while j + 1 < col.len() && col[j + 1].1 == label {
            j += 1;
        }
        out.push_str(&format!("{}-{}={};", start, col[j].0, label));
        i = j + 1;
    }
    out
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
        let mut sir_c = Vec::new();
        let mut o0_c = Vec::new();
        let mut ref_c = Vec::new();
        for n in 1..=520usize {
            let src = gen(n);
            let (a, b, c) = labels(name, n, &src);
            sir_c.push((n, a));
            o0_c.push((n, b));
            ref_c.push((n, c));
        }
        println!("C2R {name} sir: {}", compress(&sir_c));
        println!("C2R {name} O0: {}", compress(&o0_c));
        println!("C2R {name} ref: {}", compress(&ref_c));
    }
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
