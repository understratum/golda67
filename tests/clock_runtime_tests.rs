#![forbid(unsafe_code)]
//! Temporary B0 harness: independent integer model, OS clocks and error injection.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
const DECODE:&str=include_str!("../runtime/host/clock_decode.gld");
fn library()->String{format!("{DECODE}\n{}",include_str!("../runtime/host/linux_clock.gld").replacen("import \"clock_decode.gld\"","",1))}
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}

#[test]
fn checked_clock_signature_impurity_irq_and_target_boundaries(){
    let f=StdFn::HostClockRead;assert_eq!(StdFn::resolve(Some("time"),"host_clock_read"),Some(f));assert!(StdFn::all_names().contains(&"host_clock_read"));assert!(!f.is_pure());assert!(f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());
    for tier in TIERS {
        for expr in ["host_clock_read()","host_clock_read(1)","host_clock_read(1,&mut bytes,0)","host_clock_read(true,&mut bytes)","host_clock_read(1,&bytes)"]{assert!(compile(&format!("fn main()->int{{let mut bytes:[u8;16]=[u8(0);16]\nreturn {expr}}}"),tier,TargetOs::LinuxX86_64).is_err());}
        for ty in ["i8","int","u16","u1","bool"]{let zero=if ty=="bool"{"false"}else{"0"};assert!(compile(&format!("fn main()->int{{let mut bytes:[{ty};16]=[{zero};16]\nreturn host_clock_read(1,&mut bytes)}}"),tier,TargetOs::LinuxX86_64).is_err());}
        for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(compile("fn main()->int{let mut bytes:[u8;16]=[u8(0);16]\nreturn host_clock_read(1,&mut bytes)}",tier,target).err().unwrap().code,"E0902");}
        assert_eq!(compile("irq_safe fn main()->int{let mut bytes:[u8;16]=[u8(0);16]\nreturn host_clock_read(1,&mut bytes)}",tier,TargetOs::LinuxX86_64).err().unwrap().code,"E0509");
        assert_eq!(compile("pure fn now(bytes:&mut[u8])->int{return host_clock_read(1,bytes)}\nfn main()->int{return 0}",tier,TargetOs::LinuxX86_64).err().unwrap().code,"E0301");
        // No host call in the portable decoder: PE generation is supported,
        // but this is not a claim that the native Linux syscall works on Windows.
        let pe=compile(&format!("{DECODE}\nfn main()->int{{return 0}}"),tier,TargetOs::WindowsX86_64).unwrap();assert_eq!(&pe.bytes[..2],b"MZ");
    }
}

#[test]
fn raw_sir_cannot_grant_initialization_or_write_through_readonly_clock_storage(){
    let source="fn main()->int{let mut bytes:[u8;16]=[u8(0);16]\nreturn host_clock_read(1,&mut bytes)}";
    let base=golda::frontend::SinglePassCompiler::new(source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&base).unwrap();
    let mut uninitialized=base.clone();uninitialized.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let{init:SirExpr::ArrayRepeat{..},..}));assert_eq!(golda::sir_verify::verify_program(&uninitialized).err().unwrap().code,"E0901");
    for args in [vec![],vec![SirExpr::Int(1)],vec![SirExpr::Int(1),SirExpr::Int(0)],vec![SirExpr::Bool(true),SirExpr::Int(0)]]{let mut p=base.clone();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::HostClockRead,args}))];assert_eq!(golda::sir_verify::verify_program(&p).err().unwrap().code,"E0901");}
    // Start with structurally valid readonly u8 slice SIR, not nonexistent
    // source raw-pointer intrinsics. Replacing a read-only I/O call must fail.
    let mut readonly=golda::frontend::SinglePassCompiler::new("fn main()->int{let bytes:[u8;16]=[u8(0);16]\nlet data:&[u8]=&bytes\nreturn host_write(1,data,0,16)}",TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&readonly).unwrap();
    let mut replaced=false;for stmt in &mut readonly.funcs[0].body{if let SirStmt::Return(Some(SirExpr::StdCall{func,args}))=stmt{if *func==StdFn::HostWrite{*func=StdFn::HostClockRead;args.truncate(2);replaced=true;}}}assert!(replaced);assert_eq!(golda::sir_verify::verify_program(&readonly).err().unwrap().code,"E0901");
    assert_eq!(golda::verified::VerifiedProgram::new(&base).unwrap().for_target(TargetOs::WindowsX86_64).err().unwrap().code,"E0902");
}

#[test]
fn clock_os_calls_are_not_oracle_agreement(){
    let p=golda::compile_to_sir_with_tier("fn main()->int{let mut bytes:[u8;16]=[u8(0);16]\nreturn host_clock_read(1,&mut bytes)}",OptTier::O0).unwrap();assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,path::{Path,PathBuf},process::{Command,Output,Stdio},sync::atomic::{AtomicU64,Ordering},time::{Duration,Instant}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_clock_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],p:&Path){fs::write(p,bytes).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"stdout={:?} stderr={}",r.stdout,String::from_utf8_lossy(&r.stderr));}
    fn modes(art:&golda::BuildArtifact)->[Vec<u8>;2]{[art.bytes.clone(),golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap()]}
    fn expected(sec:i64,ns:i64)->i64{if sec<0||!(0..1000000000).contains(&ns){-22}else{i64::try_from(i128::from(sec)*1000000000+i128::from(ns)).unwrap_or(-75)}}

    #[test]
    fn portable_decoder_matches_independent_wide_integer_model_at_boundaries(){
        let cases=[(0,0),(1,999999999),(9223372035,999999999),(9223372036,854775806),(9223372036,854775807),(9223372036,854775808),(9223372036,999999999),(9223372037,0),(i64::MAX,0),(i64::MIN,0),(-1,0),(0,-1),(0,i64::MIN),(1,1000000000),(0,i64::MAX),(1234567,890123456)];
        let mut source=format!("{DECODE}\nfn code(sec:int,ns:int)->int{{match host_clock_combine(sec,ns){{Err(error)=>{{return error}},Ok(value)=>{{return value}},}}}}\nfn decoded(bytes:&[u8],used:int)->int{{match host_clock_decode(bytes,used){{Err(error)=>{{return error}},Ok(value)=>{{return value}},}}}}\nfn main()->int{{let mut bytes:[u8;16]=[u8(0);16]\n");
        for(sec,ns)in cases{let result=expected(sec,ns);source+=&format!("assert(code(0x{:016x},0x{:016x})==0x{:016x})\n",sec as u64,ns as u64,result as u64);for(i,b)in sec.to_le_bytes().iter().chain(ns.to_le_bytes().iter()).enumerate(){source+=&format!("bytes[{i}]=u8({b})\n");}source+=&format!("assert(decoded(&bytes,16)==0x{:016x})\n",result as u64);}
        source+="for used in -2..19 {if used!=16 {assert(decoded(&bytes,used)==-22)}}\nreturn 0}";let temp=Temp::new();for tier in TIERS{let art=compile(&source,tier,TargetOs::LinuxX86_64).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let path=temp.0.join(format!("decode{tier:?}_{j}"));exe(bytes,&path);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}}
    }

    #[test]
    fn native_clock_records_match_proc_uptime_and_preserve_bounds_and_live_registers(){
        let source=format!(r#"{}
fn live(a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->int{{
let mut storage:[u8;64]=[u8(90);64]
let bytes:&mut[u8]=&mut storage
for round in 0..1000{{
assert(host_clock_read(1,bytes.slice(7,39))==16)
assert(host_clock_decode(bytes.slice(7,39),16).unwrap_or(-1)>=0)
}}
for i in 0..7{{assert(bytes[i]==90)}}
for i in 23..64{{assert(bytes[i]==90)}}
for bad in -2..7{{if bad!=0 and bad!=1{{assert(host_clock_read(bad,bytes)==-22)}}}}
assert(host_clock_read(4294967297,bytes)==-22)
assert(host_clock_read(4294967303,bytes)==-22)
assert(host_clock_read(1,bytes.slice(0,0))==-22)
assert(host_clock_read(7,bytes.slice(0,15))==-22)
assert(text=="live across clock")
return a+b+c+d+e+f+g
}}
fn main()->int{{
assert(live(1,2,4,8,16,32,64,"live across clock")==127)
let boot=host_clock_now(HostClock::Boottime).unwrap_or(-1)
let mono=host_clock_now(HostClock::Monotonic).unwrap_or(-1)
assert(boot>=0 and mono>=0)
print_int(boot)
print("|")
print_int(mono)
return 0}}
"#,library());
        fn uptime()->f64{fs::read_to_string("/proc/uptime").unwrap().split_whitespace().next().unwrap().parse().unwrap()}
        let temp=Temp::new();for tier in TIERS{let art=compile(&source,tier,TargetOs::LinuxX86_64).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let path=temp.0.join(format!("native{tier:?}_{j}"));exe(bytes,&path);let before=uptime();let out=run(&mut crate::spawn::executable_command(std::path::Path::new(&(path))));let after=uptime();ok(&out);let text=String::from_utf8(out.stdout).unwrap();let clocks:Vec<f64>=text.split('|').map(|n|n.parse::<u64>().unwrap() as f64/1e9).collect();assert_eq!(clocks.len(),2);assert!(clocks[0]>=before-0.02&&clocks[0]<=after+0.02,"boottime outside /proc bracket: {clocks:?} {before} {after}");assert!(clocks[1]<=clocks[0]+1.0);}}
    }

    #[test]
    fn monotonic_elapsed_tracks_independent_instant_across_blocking_wait(){
        let source=format!(r#"{}
fn main()->int{{
let before=host_clock_now(HostClock::Monotonic).unwrap_or(-1)
assert(before>=0)
println("ready")
assert(host_read_byte(0)==65)
let after=host_clock_now(HostClock::Monotonic).unwrap_or(-1)
print_int(host_clock_elapsed(before,after).unwrap_or(-1))
return 0}}
"#,library());
        let temp=Temp::new();for tier in TIERS{let art=compile(&source,tier,TargetOs::LinuxX86_64).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let path=temp.0.join(format!("elapsed{tier:?}_{j}"));exe(bytes,&path);let outer=Instant::now();let mut command=crate::spawn::executable_command(std::path::Path::new(&(path)));command.stdin(Stdio::piped()).stdout(Stdio::piped());
let mut child=crate::spawn::try_spawn_command(&mut command, std::path::Path::new(&path)).unwrap_or_else(|error| panic!("{error}"));let mut stdout=BufReader::new(child.stdout.take().unwrap());let mut ready=String::new();stdout.read_line(&mut ready).unwrap();assert_eq!(ready,"ready\n");let waited=Instant::now();std::thread::sleep(Duration::from_millis(30));let lower=waited.elapsed().as_nanos();child.stdin.take().unwrap().write_all(b"A").unwrap();let mut result=String::new();std::io::Read::read_to_string(&mut stdout,&mut result).unwrap();assert_eq!(child.wait().unwrap().code(),Some(0));let upper=outer.elapsed().as_nanos();let ns=result.parse::<u128>().unwrap();assert!(ns>=lower&&ns<=upper,"clock ns {ns} outside independent Instant interval {lower}..{upper}");}}
    }

    #[test]
    fn syscall_failure_is_propagated_without_reading_or_publishing_private_timespec(){
        let source="fn main()->int{let mut bytes:[u8;32]=[u8(90);32]\nlet result=host_clock_read(1,&mut bytes)\nassert(result==-38)\nfor i in 0..32{assert(bytes[i]==90)}\nreturn 0}";
        // Fault-inject ONLY the new helper's syscall number, replacing Linux
        // clock_gettime with a guaranteed unknown syscall. This is a test-only
        // emitted-image mutation, never part of a production binary/contract.
        let marker=[0x48,0x83,0xfa,16,0x0f,0x82];let call=[0xb8,228,0,0,0,0x0f,0x05];
        let temp=Temp::new();for tier in TIERS{let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();for(j,mut bytes)in modes(&art).into_iter().enumerate(){let locations:Vec<_>=bytes.windows(marker.len()).enumerate().filter_map(|(i,w)|(w==marker).then_some(i)).collect();assert_eq!(locations.len(),1);let start=locations[0];let relative=bytes[start..start+80].windows(call.len()).position(|w|w==call).unwrap();let at=start+relative+1;bytes[at..at+4].copy_from_slice(&999999u32.to_le_bytes());let path=temp.0.join(format!("enosys{tier:?}_{j}"));exe(&bytes,&path);ok(&run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}}
    }

    #[test]
    fn timed_project_cli_preserves_source_stream_and_has_separate_timing_diagnostics(){
        let temp=Temp::new();let input=temp.0.join("проект с пробелами.gld");fs::write(&input,"import \"leaf.gld\"\n// root\n").unwrap();fs::write(temp.0.join("leaf.gld"),"// leaf\n").unwrap();let expected=b"// leaf\n\n\n\n// root\n\n";
        for tier in TIERS{let art=golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/driver/project_bundle_timed.gld"),TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let path=temp.0.join(format!("timed{tier:?}_{j}"));exe(bytes,&path);let out=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input));ok(&out);assert_eq!(out.stdout,expected);let stderr=String::from_utf8(out.stderr).unwrap();assert!(stderr.starts_with("project elapsed ns\n"));assert!(stderr.lines().nth(1).unwrap().parse::<u64>().is_ok());let missing=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(temp.0.join("missing")));assert_eq!(missing.status.code(),Some(1));assert!(missing.stdout.is_empty());assert_eq!(missing.stderr,b"project bundle failed\n-2\n");assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));let full=fs::OpenOptions::new().write(true).open("/dev/full").unwrap();let out=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input).stdout(Stdio::from(full)));assert_eq!(out.status.code(),Some(1));assert_eq!(out.stderr,b"project bundle failed\n-28\n");let mut injected=bytes.clone();let marker=[0x48,0x83,0xfa,16,0x0f,0x82];let start=injected.windows(marker.len()).position(|w|w==marker).unwrap();let call=[0xb8,228,0,0,0,0x0f,0x05];let at=start+injected[start..start+80].windows(call.len()).position(|w|w==call).unwrap()+1;injected[at..at+4].copy_from_slice(&999999u32.to_le_bytes());let failed=temp.0.join(format!("failed{tier:?}_{j}"));exe(&injected,&failed);let out=run(crate::spawn::executable_command(std::path::Path::new(&(failed))).arg(temp.0.join("missing")));assert_eq!(out.status.code(),Some(1));assert!(out.stdout.is_empty());assert_eq!(out.stderr,b"project clock failed\n-38\n");}}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
