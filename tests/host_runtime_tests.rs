#![forbid(unsafe_code)]
//! R1 host increment: real native boundary tests; no OS-error/error agreement.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{
    golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
}

#[test]
fn host_arity_types_purity_and_ctfe_contracts(){
    for func in [StdFn::HostArgCount,StdFn::HostArgAt,StdFn::HostOpen,StdFn::HostReadByte,StdFn::HostWriteByte,StdFn::HostClose]{
        assert!(!func.is_pure());assert_eq!(func.requires_linux_host(), matches!(func,StdFn::HostReadByte|StdFn::HostWriteByte));
        assert!(func.eval_comptime(&[]).is_none());
    }
    for (module,name) in [("process","host_arg_count"),("process","host_arg_at"),("fs","host_open"),("fs","host_read_byte"),("fs","host_write_byte"),("fs","host_close")] {
        assert_eq!(StdFn::resolve(Some(module),name),StdFn::resolve(None,name));
        assert!(StdFn::all_names().contains(&name));
    }
    for expression in ["host_arg_count(1)","host_arg_at()","host_arg_at(true)","host_open(7,0)","host_open(\"a\",true)","host_read_byte(\"a\")","host_close(false)","host_write_byte(1,\"a\")"]{
        let src=format!("fn main() -> int {{ let x={expression}\nreturn 0 }}");
        assert_eq!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).err().unwrap().code,"E0113","{src}");
    }
}

#[test]
fn unsupported_hosts_fail_target_gate_at_all_tiers(){
    for expression in ["host_arg_count()","len(host_arg_at(0))","host_open(\"a\",0)","host_read_byte(0)","host_write_byte(1,65)","host_close(0)"]{
        for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{
            for tier in TIERS {
                let src=format!("fn main() -> int {{ return {expression} }}");
                if target==TargetOs::WindowsX86_64 && !expression.starts_with("host_read_byte(") && !expression.starts_with("host_write_byte(") {
                    compile(&src,tier,target).unwrap();
                } else { assert_eq!(compile(&src,tier,target).err().unwrap().code,"E0902","{target:?} {tier:?} {src}"); }
            }
        }
    }
}

#[test]
fn malformed_host_sir_does_not_bypass_type_or_target_seals(){
    use golda::ast::{SirExpr,SirStmt,Type};
    let base=golda::compile_to_sir_with_tier("fn main() -> int { return host_arg_count() }",OptTier::O0).unwrap();
    for func in [StdFn::HostArgAt,StdFn::HostOpen,StdFn::HostReadByte,StdFn::HostWriteByte,StdFn::HostClose]{
        let mut p=base.clone();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func,args:vec![]}))];
        assert_eq!(golda::sir_verify::verify_program(&p).err().unwrap().code,"E0901");
    }
    let mut p=base.clone();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::HostArgAt,args:vec![SirExpr::Bool(true)]}))];
    assert!(golda::sir_verify::verify_program(&p).is_err());
    let mut p=base.clone();p.funcs[0].ret_ty=Type::Slice{elem:Box::new(Type::BitInt{signed:false,bits:8}),mutable:true};
    p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::HostArgAt,args:vec![SirExpr::Int(0)]}))];
    assert!(golda::sir_verify::verify_program(&p).is_err(),"argv became a mutable slice");
    golda::verified::VerifiedProgram::new(&base).unwrap().for_target(TargetOs::WindowsX86_64).unwrap();
}

#[test]
fn host_operations_remain_unsupported_in_offline_oracles(){
    let p=golda::compile_to_sir_with_tier("fn main() -> int { return host_arg_count() }",OptTier::O0).unwrap();
    assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));
    let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();
    assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));
    assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output},os::unix::{fs::PermissionsExt,ffi::OsStringExt},sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {fn new()->Self{let p=std::env::temp_dir().join(format!("golda_r1_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}
    impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn executable(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(command:&mut Command)->Output{
        let path = command.get_program().to_os_string();
        crate::spawn::try_output_command(command, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn successful(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}; stderr={:?}",r.stdout,r.stderr);}

    #[test]
    fn argv_bytes_bounds_lifetimes_and_register_pressure(){
        let src=r#"
fn argument(index: int) -> str { return host_arg_at(index) }
fn consume(a: int,b: int,c: int,d: int,e: int,f: int,g: int) -> int {
    let text=argument(1)
    assert(host_arg_count()==4)
    assert(str_len(text)==2)
    assert(str_byte_at(text,0)==255)
    assert(str_byte_at(text,1)==254)
    assert(str_len(argument(2))==0)
    assert(str_eq(argument(3),"hello world"))
    assert(str_len(argument(-1))==0)
    assert(str_len(argument(4))==0)
    assert(str_len(argument(9223372036854775807))==0)
    return a+b+c+d+e+f+g
}
fn main() -> int { assert(consume(1,2,4,8,16,32,64)==127)
return 0 }
"#;
        let tmp=Temp::new();
        for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();
            for diagnostic in [false,true]{
                let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();
                let exe=tmp.0.join(format!("argv_{tier:?}_{diagnostic}"));executable(&bytes,&exe);
                successful(run(crate::spawn::executable_command(std::path::Path::new(&(&exe))).arg(std::ffi::OsString::from_vec(vec![255,254])).arg("").arg("hello world")));
            }
        }
    }

    #[test]
    fn syscall_helpers_preserve_live_golda_registers_and_string_parameters(){
        let src=r#"
fn emit(path: str,a: int,b: int,c: int,d: int,e: int,f: int,g: int) -> int {
    let fd=host_open(path,1)
    assert(fd>=0)
    assert(str_len(path)==10)
    assert(host_write_byte(fd,65)==0)
    assert(host_write_byte(fd,0)==0)
    assert(str_eq(path,"output.bin"))
    assert(host_close(fd)==0)
    return a+b+c+d+e+f+g
}
fn main() -> int { assert(emit(black_box("output.bin"),1,2,4,8,16,32,64)==127)
return 0 }
"#;
        let tmp=Temp::new();
        for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();
            for diagnostic in [false,true]{
                let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();
                let exe=tmp.0.join(format!("registers_{tier:?}_{diagnostic}"));executable(&bytes,&exe);
                successful(run(crate::spawn::executable_command(std::path::Path::new(&(&exe))).current_dir(&tmp.0)));
                assert_eq!(std::fs::read(tmp.0.join("output.bin")).unwrap(),[65,0]);
            }
        }
    }

    #[test]
    fn binary_copy_with_golda_result_option_and_real_argv_all_tiers(){
        let tmp=Temp::new();let input=tmp.0.join("данные с пробелом.bin");let output=tmp.0.join("копия с пробелом.bin");
        let source=Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/copy_probe.gld");
        let payload:Vec<_>=(0..8193).map(|n|(n%256)as u8).collect();
        for tier in TIERS{
            let art=golda::compile_file_with_options(&source,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
            let exe=tmp.0.join(format!("copy_{tier:?}"));executable(&art.bytes,&exe);
            for bytes in [payload.as_slice(),&[][..]]{
                std::fs::write(&input,bytes).unwrap();std::fs::write(&output,b"old output that must be truncated").unwrap();
                let r=run(crate::spawn::executable_command(std::path::Path::new(&(&exe))).arg(&input).arg(&output));
                assert_eq!(r.stdout,format!("{}\n",bytes.len()).as_bytes());successful(r);
                assert_eq!(std::fs::read(&output).unwrap(),bytes);
            }
            let absent=tmp.0.join("missing input");
            assert_eq!(run(crate::spawn::executable_command(std::path::Path::new(&(&exe))).arg(absent).arg(&output)).status.code(),Some(1));
            assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&exe)))).status.code(),Some(64));
        }
    }

    #[test]
    fn checked_paths_slices_errno_eof_and_descriptor_integer_boundaries(){
        let tmp=Temp::new();std::fs::write(tmp.0.join("input.bin"),[0,255]).unwrap();
        let long="x".repeat(4096);
        let src=format!(r#"
fn main() -> int {{
    let path=str_slice(black_box("input.bin_TRAILING"),0,9)
    let fd=host_open(path,0)
    assert(fd>=0)
    assert(host_read_byte(fd)==0)
    assert(host_read_byte(fd)==255)
    assert(host_read_byte(fd)==256)
    assert(host_read_byte(fd)==256)
    assert(host_close(fd)==0)
    assert(host_read_byte(fd)==-9)
    assert(host_close(fd)==-9)
    assert(host_open("does not exist",0)==-2)
    assert(host_open("input.bin\0ignored",0)==-22)
    assert(host_open("",0)==-2)
    assert(host_open("input.bin",-1)==-22)
    assert(host_open("input.bin",2)==-22)
    assert(host_open("{long}",0)==-36)
    assert(host_close(-1)==-9)
    assert(host_close(2147483648)==-9)
    assert(host_close(4294967296)==-9)
    assert(host_read_byte(4294967296)==-9)
    assert(host_write_byte(4294967297,65)==-9)
    assert(host_write_byte(1,-1)==-22)
    assert(host_write_byte(1,256)==-22)
    let full=host_open("/dev/full",1)
    assert(full>=0)
    assert(host_write_byte(full,65)==-28)
    assert(host_close(full)==0)
    return 0
}}
"#);
        for tier in TIERS{
            let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap();let exe=tmp.0.join(format!("errors_{tier:?}"));executable(&art.bytes,&exe);
            successful(run(crate::spawn::executable_command(std::path::Path::new(&(exe))).current_dir(&tmp.0)));
            assert_eq!(std::fs::read(tmp.0.join("input.bin")).unwrap(),[0,255]);
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
