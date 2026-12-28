#![forbid(unsafe_code)]
//! Temporary B0 harness; migrate to Golda. Real OS children and byte-exact files,
//! not agreement between two unsupported offline process emulators.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}

#[test]
fn process_contracts_types_purity_and_targets(){
    for f in [StdFn::HostRun,StdFn::HostChmod]{assert!(!f.is_pure());assert!(f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());}
    for(module,name)in[("process","host_run"),("fs","host_chmod")]{assert_eq!(StdFn::resolve(Some(module),name),StdFn::resolve(None,name));assert!(StdFn::all_names().contains(&name));}
    for expr in ["host_run(\"x\",&a,0,1)","host_run(\"x\",\"argv\",0,1,2)","host_run(\"x\",&a,0,true,2)","host_chmod(1,493)","host_chmod(\"x\",true)"]{
        assert!(compile(&format!("fn main()->int {{let a:[u8;1]=[u8(0);1]\nreturn {expr}}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());
    }
    for ty in ["i8","u1","u16","int","bool"]{
        let zero=if ty=="bool"{"false"}else{"0"};assert!(compile(&format!("fn main()->int {{let a:[{ty};1]=[{zero};1]\nreturn host_run(\"x\",&a,0,1,2)}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());
    }
    for expr in ["host_run(\"x\",&a,0,1,2)","host_chmod(\"x\",493)"]{for tier in TIERS{for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{
        let src=format!("fn main()->int {{let a:[u8;1]=[u8(0);1]\nreturn {expr}}}");
        if expr.starts_with("host_run") && target==TargetOs::WindowsX86_64 {assert!(compile(&src,tier,target).is_ok());} else {assert_eq!(compile(&src,tier,target).err().unwrap().code,"E0902");}
    }}}
}

#[test]
fn process_raw_sir_cannot_launder_uninitialized_or_wrong_encoding_argv(){
    use golda::ast::Type;
    let src="fn run(args: &[u8])->int {return host_run(\"x\",args,0,1,2)}\nfn main()->int {let args:[u8;1]=[u8(0);1]\nreturn run(&args)}";
    let base=golda::frontend::SinglePassCompiler::new(src,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&base).unwrap();
    let mut uninit=base.clone();let main=uninit.funcs.iter_mut().find(|f|f.name=="main").unwrap();main.body.retain(|s|!matches!(s,SirStmt::Let{init:SirExpr::ArrayRepeat{..},..}));assert!(golda::sir_verify::verify_program(&uninit).is_err());
    let mut corrupt=base;let f=corrupt.funcs.iter_mut().find(|f|f.name=="run").unwrap();let ty=Type::Slice{elem:Box::new(Type::Bool),mutable:false};let slot=f.params[0].2;f.params[0].1=ty.clone();f.locals[slot].ty=ty;assert!(golda::sir_verify::verify_program(&corrupt).is_err());
}

#[test]
fn process_offline_oracles_are_unsupported_not_successful_noops(){
    for expr in ["host_run(\"x\",&a,0,1,2)","host_chmod(\"x\",493)"]{
        let p=golda::compile_to_sir_with_tier(&format!("fn main()->int {{let a:[u8;1]=[u8(0);1]\nreturn {expr}}}"),OptTier::O0).unwrap();
        assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));
        let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));
        assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output,Stdio},os::unix::{fs::PermissionsExt,ffi::OsStringExt},sync::atomic::{AtomicU64,Ordering},io::{Write,BufRead,BufReader},time::{Instant,Duration}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_process_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}
    impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn executable(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = crate::spawn::try_spawn_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"));
        let start=Instant::now();loop{if child.try_wait().unwrap().is_some(){return child.wait_with_output().unwrap();}if start.elapsed()>Duration::from_secs(20){let _=child.kill();let output=child.wait_with_output().unwrap();panic!("process test timed out: {output:?}");}std::thread::sleep(Duration::from_millis(2));}
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}
    fn build(src:&str,path:&Path,tier:OptTier){let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();executable(&art.bytes,path);}
    fn driver(tier:OptTier)->golda::BuildArtifact{golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/process_probe.gld"),TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap()}

    #[test]
    fn native_argv_binary_capture_exit_and_register_preservation_all_tiers(){
        let tmp=Temp::new();let child=tmp.0.join("дочерняя программа");let out=tmp.0.join("stdout bytes");let err=tmp.0.join("stderr bytes");
        build(r#"fn main()->int {assert(host_arg_count()==5)
print(host_arg_at(1))
print("|")
print(host_arg_at(2))
print("|")
print(host_arg_at(3))
print("|")
print(host_arg_at(4))
eprintln("child-error")
for fd in 3..32 {assert(host_write_byte(fd,65)==-9)}
return 37}"#,&child,OptTier::O0);
        for tier in TIERS {let art=driver(tier);for diagnostic in [false,true]{
            let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();let path=tmp.0.join(format!("parent_{tier:?}_{diagnostic}"));executable(&bytes,&path);
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&child).arg(&out).arg(&err).arg("hello world").arg("").arg(std::ffi::OsString::from_vec(vec![255,254])).arg("текст"));assert_eq!(r.stdout,b"9472");ok(r);
            assert_eq!(std::fs::read(&out).unwrap(),[b"hello world||".as_slice(),&[255,254],b"|", "текст".as_bytes()].concat());assert_eq!(std::fs::read(&err).unwrap(),b"child-error\n");
        }}
        // Callee-live scalar/string parameters survive the native boundary.
        let src=r#"fn invoke(path:str,a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->int {let args:[u8;1]=[u8(0);1]
assert(host_run(path,&args,0,1,2)==0)
assert(text=="preserved")
return a+b+c+d+e+f+g}
fn main()->int {assert(invoke(host_arg_at(1),1,2,4,8,16,32,64,"preserved")==127)
return 0}"#;
        let clean=tmp.0.join("zero");build("fn main()->int {return 0}",&clean,OptTier::O0);
        for tier in TIERS{let path=tmp.0.join(format!("pressure_{tier:?}"));build(src,&path,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&clean)));}
    }

    #[test]
    fn exec_errors_status_signals_and_permission_changes_are_distinct(){
        let tmp=Temp::new();let child=tmp.0.join("permission child");let out=tmp.0.join("out");let err=tmp.0.join("err");let missing=tmp.0.join("missing");let text=tmp.0.join("not executable format");std::fs::write(&text,b"not an executable\n").unwrap();std::fs::set_permissions(&text,std::fs::Permissions::from_mode(0o700)).unwrap();
        for tier in TIERS {
            let parent=tmp.0.join(format!("parent_{tier:?}"));executable(&driver(tier).bytes,&parent);
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&parent))).arg(&missing).arg(&out).arg(&err));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stdout,b"-2");
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&parent))).arg(&text).arg(&out).arg(&err));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stdout,b"-8");
            build("fn main()->int {return 127}",&child,tier);std::fs::set_permissions(&child,std::fs::Permissions::from_mode(0o600)).unwrap();
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&parent))).arg(&child).arg(&out).arg(&err));assert_eq!(r.stdout,b"-13");assert_eq!(r.status.code(),Some(1));
            let chmod=tmp.0.join(format!("chmod_{tier:?}"));build("fn main()->int {let path=host_arg_at(1)\nassert(host_chmod(path,493)==0)\nassert(host_chmod(path,-1)==-22)\nassert(host_chmod(path,4096)==-22)\nreturn 0}",&chmod,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(chmod))).arg(&child)));assert_eq!(std::fs::metadata(&child).unwrap().permissions().mode()&0o777,0o755);
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&parent))).arg(&child).arg(&out).arg(&err));assert_eq!(r.stdout,b"32512");ok(r);
        }
        let typed=format!("{}\nfn main()->int {{let a:[u8;1]=[u8(0);1]\nlet result=host_run_checked(host_arg_at(1),&a,0,1,2)\nmatch result {{Err(e)=>{{print_int(e)\nreturn 1}},Ok(status)=>{{match status {{HostTermination::Exited(code)=>{{print_int(code)}},HostTermination::Signaled(signal)=>{{print_int(signal)}}}}}}}}\nreturn 0}}",include_str!("../runtime/host/linux_process.gld"));
        for tier in TIERS {let parent=tmp.0.join(format!("typed_{tier:?}"));build(&typed,&parent,tier);let r=run(crate::spawn::executable_command(std::path::Path::new(&(parent))).arg(&child));assert_eq!(r.stdout,b"127");ok(r);}
        // Independent Linux child with SIGKILL: no shell, Rust/C runtime or
        // dependence on the compiler's exit lowering. syscall getpid; kill.
        let mut bytes=compile("fn main()->int{return 0}",OptTier::O0,TargetOs::LinuxX86_64).unwrap().bytes;
        let entry=u64::from_le_bytes(bytes[24..32].try_into().unwrap());let base=u64::from_le_bytes(bytes[80..88].try_into().unwrap());let offset=(entry-base)as usize;
        let code=[0xb8,39,0,0,0,0x0f,0x05,0x48,0x89,0xc7,0xbe,9,0,0,0,0xb8,62,0,0,0,0x0f,0x05,0x0f,0x0b];bytes[offset..offset+code.len()].copy_from_slice(&code);executable(&bytes,&child);
        let parent=tmp.0.join("parent_O0");let r=run(crate::spawn::executable_command(std::path::Path::new(&(parent))).arg(&child).arg(&out).arg(&err));assert_eq!(r.stdout,b"9");ok(r);
        for tier in TIERS {let parent=tmp.0.join(format!("typed_{tier:?}"));let r=run(crate::spawn::executable_command(std::path::Path::new(&(parent))).arg(&child));assert_eq!(r.stdout,b"9");ok(r);}
    }

    #[test]
    fn large_stdout_and_stderr_use_files_without_pipe_buffer_deadlock(){
        let tmp=Temp::new();let child=tmp.0.join("large child");let out=tmp.0.join("out");let err=tmp.0.join("err");
        build(r#"fn main()->int {let mut bytes:[u8;8192]=[u8(0);8192]
for i in 0..8192 {bytes[i]=u8(i & 255)}
let data:&[u8]=&bytes
for i in 0..256 {assert(host_write(1,data,0,8192)==8192)
assert(host_write(2,data,0,8192)==8192)}
return 0}"#,&child,OptTier::O0);
        let expected:Vec<u8>=(0..2097152).map(|i|(i%256)as u8).collect();
        for tier in TIERS{let parent=tmp.0.join(format!("parent_{tier:?}"));executable(&driver(tier).bytes,&parent);let r=run(crate::spawn::executable_command(std::path::Path::new(&(parent))).arg(&child).arg(&out).arg(&err));assert_eq!(r.stdout,b"0");ok(r);assert_eq!(std::fs::read(&out).unwrap(),expected);assert_eq!(std::fs::read(&err).unwrap(),expected);}
    }

    #[test]
    fn malformed_argv_bounds_and_failed_runs_do_not_leak_fds_or_children(){
        let tmp=Temp::new();let child=tmp.0.join("child");build("fn main()->int{return 0}",&child,OptTier::O0);
        let src=r#"fn main()->int {
let mut bytes:[u8;65537]=[u8(0);65537]
let data:&[u8]=&bytes
assert(host_run("/missing",data,0,1,2)==-7)
assert(host_run("/missing",data.slice(0,4097),0,1,2)==-7)
assert(host_run("/missing",data.slice(0,0),0,1,2)==-22)
assert(host_run(host_arg_at(1),data.slice(0,4096),0,1,2)==0)
let mut maximum:[u8;65536]=[u8(65);65536]
maximum[65535]=u8(0)
assert(host_run(host_arg_at(1),&maximum,0,1,2)==0)
let nulpath="a\0b"
assert(host_run(nulpath,data.slice(0,1),0,1,2)==-22)
assert(host_chmod(nulpath,493)==-22)
println("before")
assert(host_read_byte(0)==65)
for i in 0..32 {assert(host_run("/golda/missing/executable",data.slice(0,1),0,1,2)==-2)
assert(host_run(host_arg_at(1),data.slice(0,1),0,1,2)==0)
assert(host_run(host_arg_at(1),data.slice(0,1),0,999999,2)==-9)}
println("after")
assert(host_read_byte(0)==66)
return 0}"#;
        for tier in TIERS {let parent=tmp.0.join(format!("leaks_{tier:?}"));build(src,&parent,tier);let mut c=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(parent))).arg(&child).stdin(Stdio::piped()).stdout(Stdio::piped()), std::path::Path::new(&(parent))).unwrap();let mut output=BufReader::new(c.stdout.take().unwrap());let mut input=c.stdin.take().unwrap();let mut line=String::new();output.read_line(&mut line).unwrap();assert_eq!(line,"before\n");let count=std::fs::read_dir(format!("/proc/{}/fd",c.id())).unwrap().count();input.write_all(b"A").unwrap();line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"after\n");let after=std::fs::read_dir(format!("/proc/{}/fd",c.id())).unwrap().count();assert_eq!(count,after);assert!(std::fs::read_to_string(format!("/proc/{0}/task/{0}/children",c.id())).unwrap().trim().is_empty());input.write_all(b"B").unwrap();assert_eq!(c.wait().unwrap().code(),Some(0));}
    }

    #[test]
    fn redirects_work_with_closed_standard_fds_and_empty_child_environment(){
        let tmp=Temp::new();let child=tmp.0.join("child");let out=tmp.0.join("out");let err=tmp.0.join("err");
        // The system env executable is an external test oracle, never a helper
        // of emitted Golda programs. Empty environment => no captured bytes.
        let src=r#"fn main()->int {
let input=host_open("/dev/null",0)
let output=host_open(host_arg_at(2),1)
let errors=host_open(host_arg_at(3),1)
assert(host_close(0)==0)
assert(host_close(1)==0)
assert(host_close(2)==0)
let argv:[u8;1]=[u8(0);1]
let status=host_run(host_arg_at(1),&argv,input,output,errors)
assert(status==0)
assert(host_close(input)==0)
assert(host_close(output)==0)
assert(host_close(errors)==0)
return 0}"#;
        for tier in TIERS{let parent=tmp.0.join(format!("closed_{tier:?}"));build(src,&parent,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(&parent))).arg("/usr/bin/env").arg(&out).arg(&err).env("GOLDA_MUST_NOT_LEAK","present")));assert!(std::fs::read(&out).unwrap().is_empty());assert!(std::fs::read(&err).unwrap().is_empty());
            build("fn main()->int {print(\"out\")\neprintln(\"err\")\nreturn 0}",&child,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(parent))).arg(&child).arg(&out).arg(&err)));assert_eq!(std::fs::read(&out).unwrap(),b"out");assert_eq!(std::fs::read(&err).unwrap(),b"err\n");}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
