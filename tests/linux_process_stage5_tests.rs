#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{
    golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn packed_argv_is_checked_atomic_and_runs_a_child_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-argv-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir(&root).unwrap();
    let source=r#"
fn main()->int {
 let path:[u8;7]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(115),u8(104)]
 let flag:[u8;2]=[u8(45),u8(99)]
 let command:[u8;7]=[u8(101),u8(120),u8(105),u8(116),u8(32),u8(51),u8(55)]
 let dummy:[u8;1]=[u8(0)]
 let dummy_view: &[u8]=&dummy
 let empty: &[u8]=dummy_view.slice(0,0)
 let mut argv:[u8;32]=[u8(90);32]
 let first=std.os.argv_append(&mut argv,0,&path).unwrap_or(-1)
 assert(first==8 and argv[7]==0 and argv[8]==90)
 let second=std.os.argv_append(&mut argv,first,&flag).unwrap_or(-1)
 let end=std.os.argv_append(&mut argv,second,&command).unwrap_or(-1)
 assert(end==19 and argv[18]==0 and argv[19]==90)
 let argv_view: &[u8]=&argv
 match std.os.run(&path,argv_view.slice(0,end),0,1,2) {
  Ok(status)=>match status {
    ProcessStatus::Exited(code)=>assert(code==37),
    ProcessStatus::Signaled(_)=>return 1,
  },
  Err(error)=>return error,
 }
 let mut data:[u8;8]=[u8(90);8]
 let nonutf:[u8;2]=[u8(255),u8(254)]
 assert(std.os.argv_append(&mut data,0,&nonutf).unwrap_or(-1)==3)
 assert(data[0]==255 and data[1]==254 and data[2]==0 and data[3]==90)
 assert(std.os.argv_append(&mut data,3,empty).unwrap_or(-1)==4)
 let bad:[u8;3]=[u8(65),u8(0),u8(66)]
 match std.os.argv_append(&mut data,4,&bad) {Err(e)=>assert(e == -22),Ok(_)=>return 2}
 assert(data[4]==90 and data[7]==90)
 match std.os.argv_append(&mut data,4,&command) {Err(e)=>assert(e == -7),Ok(_)=>return 3}
 assert(data[4]==90 and data[7]==90)
 match std.os.argv_append(&mut data,-1,empty) {Err(e)=>assert(e == -22),Ok(_)=>return 4}
 match std.os.argv_append(&mut data,5,empty) {Err(e)=>assert(e == -22),Ok(_)=>return 5}
 let mut overlap:[u8;8]=[u8(65),u8(66),u8(67),u8(68),u8(69),u8(70),u8(71),u8(72)]
 assert(std.os.argv_append((&mut overlap).slice(1,8),0,(&overlap).slice(0,3)).unwrap_or(-1)==4)
 if overlap[0]!=65 {return 40}
 if overlap[1]!=65 {return 41}
 if overlap[2]!=66 {return 42}
 if overlap[3]!=67 {return 43}
 if overlap[4]!=0 {return 44}
 let mut many:[u8;4097]=[u8(0);4097]
 assert(std.os.argv_append(&mut many,4095,empty).unwrap_or(-1)==4096)
 match std.os.argv_append(&mut many,4096,empty) {Err(e)=>assert(e == -7),Ok(_)=>return 6}
 let mut large:[u8;65537]=[u8(65);65537]
 large[65534]=u8(0)
 assert(std.os.argv_append(&mut large,65535,empty).unwrap_or(-1)==65536)
 match std.os.argv_append(&mut large,65536,empty) {Err(e)=>assert(e == -7),Ok(_)=>return 7}
 match std.os.argv_append(&mut large,65537,empty) {Err(e)=>assert(e == -7),Ok(_)=>return 8}
 assert(large[65536]==65)
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?} stdout={:?} stderr={:?}",out.stdout,out.stderr);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn argv_builder_rejects_wrong_types_and_mutability(){
    for expr in ["std.os.argv_append(&out,0,&arg)","std.os.argv_append(&mut out,0,&words)","std.os.argv_append(&mut out,true,&arg)"] {
        let src=format!("fn main()->int {{ let mut out:[u8;8]=[u8(0);8]\nlet arg:[u8;1]=[u8(1)]\nlet words:[int;1]=[1]\nlet x={expr}\nreturn 0 }}");
        assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"accepted {expr}");
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn signal_and_process_retry_cleanup_policy_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-process-fault-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir(&root).unwrap();
    let src=r#"
fn main()->int {
 let pid=std.os.current_pid()
 let valid=std.os.process_id_from_int(std.os.process_id_value(pid)).unwrap_or(new ProcessId {value: -1})
 assert(std.os.process_id_value(valid)==std.os.process_id_value(pid))
 match std.os.process_id_from_int(0) { Err(e)=>assert(e == -22), Ok(_)=>return 4 }
 match std.os.process_id_from_int(-1) { Err(e)=>assert(e == -22), Ok(_)=>return 5 }
 match std.os.process_id_from_int(2147483648) { Err(e)=>assert(e == -22), Ok(_)=>return 6 }
 let high=std.os.process_id_from_int(2147483647).unwrap_or(new ProcessId {value: 0})
 assert(std.os.process_id_value(high)==2147483647)
 match std.os.send_signal(new ProcessId {value: 0},Signal::Continue) { Err(e)=>assert(e == -22), Ok(_)=>return 7 }
 match std.os.send_signal(new ProcessId {value: -1},Signal::Continue) { Err(e)=>assert(e == -22), Ok(_)=>return 8 }
 match std.os.send_signal(new ProcessId {value: 2147483648},Signal::Continue) { Err(e)=>assert(e == -22), Ok(_)=>return 9 }
 match std.os.send_signal(pid,Signal::Continue) { Err(e)=>assert(e == -4), Ok(_)=>return 1 }
 let fake=new PidFd {value: 0, process: pid}
 match std.os.pidfd_send_signal(fake,Signal::Continue) {Err(e)=>assert(e == -4), Ok(_)=>return 10}
 let path:[u8;9]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(116),u8(114),u8(117),u8(101)]
 let args:[u8;10]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(116),u8(114),u8(117),u8(101),u8(0)]
 match std.os.run(&path,&args,0,1,2) { Err(e)=>assert(e == -11), Ok(_)=>return 2 }
 match std.os.run(&path,&args,0,1,2) {
   Err(e)=>return e,
   Ok(s)=>match s { ProcessStatus::Exited(n)=>assert(n==0), ProcessStatus::Signaled(_)=>return 3 },
 }
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));let report=root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_process_fault.py")).arg(&report).arg(&exe).output().unwrap();
        assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
        let stats=std::fs::read_to_string(report).unwrap();
        assert!(stats.contains("\"calls\": {\"kill\": 1, \"pidfd_send_signal\": 1, \"fork\": 2, \"wait4\": 2}"),"{tier:?}: {stats}");
        assert!(stats.contains("\"injected\": {\"kill\": 1, \"pidfd_send_signal\": 1, \"fork\": 1, \"wait4\": 1}"),"{tier:?}: {stats}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn reduced_stack_host_run_uses_private_frame_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-reduced-stack-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir(&root).unwrap();
    let child=root.join("child");
    let child_art=compile("fn main()->int{return 37}",OptTier::O0,TargetOs::LinuxX86_64).unwrap();
    std::fs::write(&child,child_art.bytes).unwrap();
    std::fs::set_permissions(&child,std::fs::Permissions::from_mode(0o700)).unwrap();
    let source=r#"
fn main()->int {
 let data:[u8;2]=[u8(65),u8(0)]
 let view:&[u8]=&data
 let status=host_run(host_arg_at(1),view,0,1,2)
 print_int(status)
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let parent=root.join(format!("parent-{tier:?}"));
        std::fs::write(&parent,art.bytes).unwrap();
        std::fs::set_permissions(&parent,std::fs::Permissions::from_mode(0o700)).unwrap();
        // The old 37000-byte stack frame cannot fit here. Keep the limit above
        // the standalone executable's own startup floor (8--10 KiB is not a
        // stable host_run probe), and do not use a timeout wrapper at this size.
        let out=Command::new("python3").arg("-c").arg("import os,resource,sys; resource.setrlimit(resource.RLIMIT_STACK,(24576,24576)); os.execv(sys.argv[1],[sys.argv[1],sys.argv[2]])").arg(&parent).arg(&child).output().unwrap();
        assert_eq!(out.status.code(),Some(0),"{tier:?} stdout={:?} stderr={:?}",out.stdout,out.stderr);
        assert_eq!(out.stdout,b"9472","{tier:?}: {:?}",out.stdout);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[path = "support/spawn.rs"]
mod spawn;
