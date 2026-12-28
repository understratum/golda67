#![forbid(unsafe_code)]
//! Temporary B0 declaration/module contract harness; independent scalar oracles
//! and native executions are evidence only for the exercised inputs.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None)}

#[test]
fn declaration_signature_and_single_definition_seals(){
    let cases=[
        "fn f(x:int)->int;\nfn f(x:bool)->int{return 0}",
        "fn f(x:u5)->int;\nfn f(x:u6)->int{return 0}",
        "fn f(x:int[0..7])->int;\nfn f(x:int[0..8])->int{return 0}",
        "fn f(x:int)->int;\nfn f(x:int)->bool{return true}",
        "fn f(x:int)->int;\nfn f()->int{return 0}",
        "fn f(x:&[u8])->int;\nfn f(x:&mut[u8])->int{return 0}",
        "fn f(comptime x:int)->int;\nfn f(x:int)->int{return x}",
        "pure fn f(x:int)->int;\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int;\npure fn f(x:int)->int{return x}",
        "fn f()->int{return 1}\nfn f()->int{return 2}",
        "fn f(x:int)->int;\nfn f(x:bool)->int;",
        "fn f[T](x:T)->T{return x}\nfn f[T](x:T)->T{return x}",
        "fn f[T](x:T)->T{return x}\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int;\nfn f[T](x:T)->T{return x}",
        "fn f[T](x:T)->T;",
    ];
    for tier in TIERS{for source in cases{assert_eq!(compile(&format!("{source}\nfn main()->int{{return 0}}"),tier).err().unwrap().code,"E0112","{source} {tier:?}");}}
}

#[test]
fn unresolved_declarations_fail_even_when_unused_and_diagnostics_are_stable(){
    for tier in TIERS{for source in ["fn missing()->int;\nfn main()->int{return 0}","fn main()->int;","pure fn missing()->int;\nfn main()->int{return 0}"]{assert_eq!(compile(source,tier).err().unwrap().code,"E0113");}
        for _ in 0..8{let error=compile("fn zebra()->int;\nfn alpha()->int;\nfn main()->int{return 0}",tier).err().unwrap();assert_eq!(error.code,"E0113");assert!(error.title.contains("zebra"));}
        // No implicit pre-scan added: historical undeclared forward call stays E0012.
        assert_eq!(compile("fn main()->int{return later(7)}\nfn later(x:int)->int{return x}",tier).err().unwrap().code,"E0012");
    }
}

#[test]
fn contracts_alpha_rename_but_do_not_change_or_disappear(){
    let valid="pure fn f(x:int)->int requires x>=0 ensures result>=x;\npure fn f(y:int)->int requires y>=0 ensures result>=y{return y}\npure fn f(z:int)->int requires z>=0 ensures result>=z;\nfn main()->int{return f(7)-7}";
    for tier in TIERS{compile(valid,tier).unwrap();}
    for source in [
        "fn f(x:int)->int requires x>=0;\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int ensures result>=0;\nfn f(x:int)->int{return x}",
        "fn f(x:int)->int requires x>=0;\nfn f(x:int)->int requires x>0{return x}",
        "fn f(x:int,y:int)->int requires x>=y;\nfn f(a:int,b:int)->int requires b>=a{return a}",
        "fn f(result:int)->int ensures result>=0;\nfn f(x:int)->int ensures x>=0{return x}",
        "fn f(result:int,other:int) ensures result>=0;\nfn f(x:int,result:int) ensures result>=0{return}",
    ]{for tier in TIERS{assert_eq!(compile(&format!("{source}\nfn main()->int{{return 0}}"),tier).err().unwrap().code,"E0112","{source}");}}
}

#[test]
fn prototypes_do_not_fabricate_ctfe_purity_lifetimes_or_contract_proofs(){
    for tier in TIERS{
        assert_eq!(compile("pure fn later()->int;\nconst N=later()\npure fn later()->int{return 7}\nfn main()->int{return N}",tier).err().unwrap().code,"E0402");
        for src in [
            "pure fn later()->int;\npure fn later()->int{return host_arg_count()}\nfn main()->int{return 0}",
            "fn f(x:int)->int requires x>0;\nfn main()->int{return f(0)}\nfn f(x:int)->int requires x>0{return x}",
            "fn f(x:int)->int ensures result>x;\nfn f(x:int)->int ensures result>x{return x}\nfn main()->int{return 0}",
            "fn bad()->&[int];\nfn bad()->&[int]{let a:[int;1]=[7]\nreturn &a}\nfn main()->int{return 0}",
        ]{assert!(compile(src,tier).is_err(),"{src}");}
        compile("fn f()->int{return 7}\nfn f()->int;\npure fn g()->int{return f()}\nconst N=g()\nfn main()->int{return N-7}",tier).unwrap();
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output},os::unix::fs::PermissionsExt,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_declarations_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}
    fn file(path:&Path,tier:OptTier)->Result<golda::BuildArtifact,String>{golda::compile_file_with_options(path,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None)}

    #[test]
    fn mutual_recursion_agrees_with_independent_scalar_oracles_and_native(){
        for tier in TIERS{for n in 0..24{let source=format!("fn odd(n:int)->bool;\nfn even(n:int)->bool{{if n<=0{{return true}}\nreturn odd(n-1)}}\nfn odd(x:int)->bool{{if x<=0{{return false}}\nreturn even(x-1)}}\nfn main()->int{{if even({n}){{return 0}}\nreturn 1}}");let art=compile(&source,tier).unwrap();let expected=i64::from(n%2!=0);let value=golda::reference_eval::Value::Int(expected);if n<8 {let baseline=golda::frontend::SinglePassCompiler::new(&source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&baseline).unwrap();assert_eq!(golda::reference_eval::evaluate(&baseline,"main",&[],&mut 100000).unwrap(),value);let vm=golda::oracle_vm::PreparedProgram::new(&baseline).unwrap();assert_eq!(vm.execute("main",&[],&mut 100000,&mut golda::oracle_vm::Scratch::default()).unwrap(),value);assert_eq!(golda::memory_oracle::execute(&baseline,&[],Default::default()).unwrap().return_code,expected);}let tmp=Temp::new();let path=tmp.0.join("program");exe(&art.bytes,&path);assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))).status.code(),Some(expected as i32));}}
    }

    #[test]
    fn project_fixture_typed_returns_tests_and_deterministic_binary(){
        let source=Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/r1/declarations/probe.gld");let tmp=Temp::new();for tier in TIERS{let first=file(&source,tier).unwrap();assert_eq!(first.bytes,file(&source,tier).unwrap().bytes);for diagnostic in [false,true]{let path=tmp.0.join(format!("probe_{tier:?}_{diagnostic}"));exe(&golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&first.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap(),&path);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}}
    }

    #[test]
    fn cyclic_diamond_imports_share_declared_global_identity_and_reject_duplicates(){
        let tmp=Temp::new();std::fs::write(tmp.0.join("interface.gld"),"fn left(n:int)->int;\nfn right(n:int)->int;\n").unwrap();std::fs::write(tmp.0.join("left.gld"),"import \"interface.gld\"\nimport \"right.gld\"\nfn left(n:int)->int{if n<=0{return 0}\nreturn right(n-1)+1}\n").unwrap();std::fs::write(tmp.0.join("right.gld"),"import \"interface.gld\"\nimport \"left.gld\"\nfn right(n:int)->int{if n<=0{return 0}\nreturn left(n-1)+1}\n").unwrap();let entry=tmp.0.join("main.gld");std::fs::write(&entry,"import \"left.gld\"\nimport \"right.gld\"\nfn main()->int{return left(13)-13}\n").unwrap();
        for tier in TIERS{let artifact=file(&entry,tier).unwrap();assert_eq!(artifact.program.funcs.iter().filter(|f|f.name=="left").count(),1);let path=tmp.0.join(format!("cycle_{tier:?}"));exe(&artifact.bytes,&path);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}
        std::fs::write(tmp.0.join("other.gld"),"fn left(n:int)->int{return n}\n").unwrap();std::fs::write(&entry,"import \"left.gld\"\nimport \"other.gld\"\nfn main()->int{return 0}").unwrap();assert!(file(&entry,OptTier::O0).err().unwrap().contains("E0112"));
        std::fs::write(&entry,"import \"interface.gld\"\nfn main()->int{return 0}").unwrap();assert!(file(&entry,OptTier::O0).err().unwrap().contains("E0113"));
    }

    #[test]
    fn forward_owned_and_borrowed_abi_retains_mandatory_safety_checks(){
        let src="fn echo(s:str)->str;\nfn sum(data:&[u5])->int;\nfn main()->int{let text=echo(\"preserved\")\nassert(text==\"preserved\")\nlet data:[u5;3]=[u5(1),u5(7),u5(23)]\nassert(sum(&data)==31)\nreturn 0}\nfn echo(value:str)->str{return value}\nfn sum(input:&[u5])->int{let mut result=0\nfor i in 0..len(input){result=result+i64(input[i])}\nreturn result}";
        let tmp=Temp::new();for tier in TIERS{let artifact=compile(src,tier).unwrap();let path=tmp.0.join(format!("abi_{tier:?}"));exe(&artifact.bytes,&path);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
