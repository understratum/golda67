#![forbid(unsafe_code)]
use golda::{ast::*,cpu::CpuFeatures,compile_source_with_options};
fn compile(src:&str,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None)}
fn good(src:&str){for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{compile(src,tier).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));}}
fn bad(src:&str,part:&str){let e=compile(src,OptTier::O0).err().expect("invalid borrow accepted");assert!(e.title.contains(part),"{e:?}");}
#[test]
fn scalar_borrow_deref_and_multiple_readers(){good("fn read(x: &int) -> int { return *x }\nfn main() -> int {\nlet mut x = black_box(7)\nlet r: &int = &x\nlet s = &x\nreturn read(r) + *s\n}");}
#[test]
fn write_while_live_rejected(){bad("fn main() -> int {\nlet mut x = black_box(7)\nlet r = &x\nx = 9\nreturn *r\n}","shared reference is live");}
#[test]
fn write_after_last_use_is_allowed(){good("fn main() -> int {\nlet mut x = black_box(7)\nlet r = &x\nlet y = *r\nx = 9\nreturn x + y\n}");}
#[test]
fn shared_local_cannot_escape(){bad("fn escape() -> &int {\nlet x = black_box(7)\nreturn &x\n}\nfn main() -> int { return *escape() }","shared-reference read");}
#[test]
fn shared_referent_encoding_is_invariant(){bad("fn f(x: &u8) -> int { return *x }\nfn main() -> int {\nlet x = black_box(7)\nreturn f(&x)\n}","storage");}
#[test]
fn borrowed_parameter_can_be_returned(){good("fn identity(x: &int) -> &int { return x }\nfn main() -> int {\nlet x = black_box(7)\nlet r = identity(&x)\nreturn *r\n}");}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn native(src:&str,tier:OptTier)->i32 {
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicUsize,Ordering}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    let artifact=compile(src,tier).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
    let dir=std::env::temp_dir().join(format!("golda_shared_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,artifact.bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_20: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_20},Err(e)=>panic!("{e}")
    }
}
    let _=std::fs::remove_dir_all(dir);result.unwrap().status.code().unwrap_or(-1)
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_scalar_reference_reads_and_fat_abi_all_tiers(){
    let sources=[
        ("fn read(x: &int) -> int { return *x }\nfn main() -> int {\nlet x=black_box(37)\nreturn read(&x)\n}",37),
        ("fn identity(x: &int) -> &int { return x }\nfn main() -> int {\nlet x=black_box(23)\nlet r=identity(&x)\nreturn *r\n}",23),
        ("fn read(x: &bool) -> bool { return *x }\nfn main() -> int {\nlet x=black_box(true)\nif read(&x) { return 17 }\nreturn 99\n}",17),
        ("fn read(x: &float) -> float { return *x }\nfn main() -> int {\nlet x=black_box(1.5)\nif read(&x) == 1.5 { return 19 }\nreturn 99\n}",19),
        ("fn read(x: &f32) -> f32 { return *x }\nfn main() -> int {\nlet x: f32=black_box(1.5)\nif read(&x) == 1.5 { return 21 }\nreturn 99\n}",21),
        ("fn read(x: &u8) -> u8 { return *x }\nfn main() -> int {\nlet x: u8=black_box(241)\nreturn read(&x)\n}",241),
    ];
    for (src,want) in sources{for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{assert_eq!(native(src,tier),want,"{tier:?}: {src}");}}
}
#[test]
fn shared_alias_copy_and_return_keep_the_freeze(){
    for setup in ["let r=&x\nlet s=r", "let s=identity(&x)","let r=&x\nlet s=black_box(r)"] {
        bad(&format!("fn identity(p: &int) -> &int {{ return p }}\nfn main() -> int {{\nlet mut x=black_box(7)\n{setup}\nx=9\nreturn *s\n}}"),"shared reference is live");
    }
}
#[test]
fn branches_and_backedges_respect_live_shared_references(){
    bad("fn main() -> int {\nlet mut x=black_box(7)\nlet r=&x\nif black_box(true) { x=8 }\nreturn *r\n}","shared reference is live");
    bad("fn main() -> int {\nlet mut x=black_box(7)\nlet r=&x\nwhile black_box(false) { x=8 }\nreturn *r\n}","shared reference is live");
    good("fn main() -> int {\nlet mut x=black_box(7)\nif black_box(true) {\nlet r=&x\nlet y=*r\n}\nx=9\nreturn x\n}");
}
#[test]
fn constant_initialized_address_is_not_substituted_by_value(){good("fn main() -> int {\nlet x=37\nlet r=&x\nreturn *r\n}");}
#[test]
fn generic_shared_references_infer_the_referent(){good("fn read[T](x: &T) -> T { return *x }\nfn main() -> int {\nlet x=37\nreturn read(&x)\n}");}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_constant_referents_and_borrowed_by_value_parameters(){
    for src in ["fn main() -> int {\nlet x=37\nlet r=&x\nreturn *r\n}","fn local(x: int) -> int { return *&x }\nfn main() -> int { return local(37) }","pure fn local(x: int) -> int { return *&x }\nfn main() -> int { return local(37) }"] {
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{assert_eq!(native(src,tier),37,"{tier:?}: {src}");}
    }
}
#[test]
fn rebinding_a_reference_releases_only_its_old_origin(){good("fn main() -> int {\nlet mut x=black_box(1)\nlet y=black_box(2)\nlet mut r=&x\nr=&y\nx=7\nreturn *r + x\n}");bad("fn main() -> int {\nlet x=black_box(1)\nlet mut y=black_box(2)\nlet mut r=&x\nr=&y\ny=7\nreturn *r\n}","shared reference is live");}
#[test]
fn corrupt_reference_encoding_and_forged_fat_carriers_fail_mandatory_gate(){
    use golda::{frontend::SinglePassCompiler,stdlib::{StdFn,RefKind},sir_verify::verify_program};
    let base=SinglePassCompiler::new("fn main() -> int {\nlet x=7\nlet r=&x\nreturn *r\n}",TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    let mut wrong=base.clone();let ret=wrong.funcs[0].body.iter_mut().find_map(|s|if let SirStmt::Return(Some(e))=s{Some(e)}else{None}).unwrap();
    let SirExpr::StdCall {func,..}=ret else{panic!()};*func=StdFn::SharedRead {kind:RefKind::Float};assert!(verify_program(&wrong).is_err());
    let mut forged=base.clone();for s in &mut forged.funcs[0].body{if let SirStmt::Let {init:SirExpr::StdCall {func,args},..}=s{if *func==StdFn::SharedBorrow{*func=StdFn::FatPtrMake;*args=vec![SirExpr::Int(4096),SirExpr::Int(1)];}}}assert!(verify_program(&forged).is_err());
    let mut uninit=base;uninit.funcs[0].body.remove(0);assert!(verify_program(&uninit).is_err());
}
#[test]
fn scalar_references_cannot_be_cast_to_raw_or_mutable_slices(){
    let e=compile("fn main() -> int {\nlet x=7\nlet r=&x\nreturn fat_ptr_raw_ptr(r)\n}",OptTier::O0).err().expect("raw reference erasure accepted");assert!(e.code=="E0113"||e.code=="E0012");
    assert!(compile("fn main() -> int {\nlet mut x=7\nlet r=&mut x\nreturn 0\n}",OptTier::O0).is_err());
}
#[test]
fn reference_annotations_cannot_smuggle_unproved_nonzero_facts(){
    assert!(compile("fn divide(p: &int[1..2]) -> int { return 10 / *p }\nfn main() -> int {\nlet x=0\nreturn divide(&x)\n}",OptTier::O0).is_err());
    assert!(compile("fn main() -> int {\nlet x=0\nlet r=&x\nreturn 10 / *r\n}",OptTier::O0).is_err());
    good("fn main() -> int {\nlet x=7\nlet r=&x\nreturn div_or(10,*r,0)\n}");
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_multiple_references_cross_the_register_argument_limit(){
    let src="fn sum(a: &int,b: &int,c: &int,d: &int) -> int { return *a + *b + *c + *d }\nfn main() -> int {\nlet a=1\nlet b=2\nlet c=4\nlet d=8\nreturn sum(&a,&b,&c,&d)\n}";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{assert_eq!(native(src,tier),15,"{tier:?}");}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_borrowed_storage_is_not_register_only_or_recolored_after_address_use(){
    for (src,want) in [
        ("fn main() -> int {\nlet x=black_box(7)\nlet r=&x\nlet y=black_box(99)\nreturn *r+y\n}",106),
        ("fn main() -> int {\nlet x=black_box(7)\nlet r=&x\nlet mut total=0\nfor i in 0..10 { total=total+x }\nreturn *r+total\n}",77),
    ] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{assert_eq!(native(src,tier),want,"{tier:?}");}}
}
#[test]
fn typed_aggregate_reference_field_keeps_its_referent_schema_and_freeze(){
    let prefix="struct Holder { value: &int }\nfn wrap(x: &int) -> Holder { return new Holder { value: x } }\n";
    good(&format!("{prefix}fn main() -> int {{\nlet mut x=black_box(37)\nlet h=wrap(&x)\nlet n=*h.value\nx=5\nreturn n+x\n}}"));
    bad(&format!("{prefix}fn main() -> int {{\nlet mut x=black_box(37)\nlet h=wrap(&x)\nx=5\nreturn *h.value\n}}"),"shared reference");
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_recursive_aggregate_reference_output_reads_the_original_referent(){
    let src="struct Holder { value: &int }\nfn wrap(n: int, x: &int) -> Holder {\nif n == 0 { return new Holder { value: x } }\nreturn wrap(n-1,x)\n}\nfn main() -> int {\nlet x=black_box(42)\nlet h=wrap(7,&x)\nreturn *h.value\n}";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{assert_eq!(native(src,tier),42,"{tier:?}");}
}

#[path = "support/spawn.rs"]
mod spawn;
