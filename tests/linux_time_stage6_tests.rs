#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[test]
fn sleep_and_realtime_are_typed_and_target_gated(){
    let sources=[
        "fn main()->int { let x=std.os.sleep_ms(0)\nreturn 0 }",
        "fn main()->int { let x=std.os.clock_gettime(Clock::Realtime)\nreturn 0 }",
    ];
    for source in sources {
        compile(source,OptTier::O0,TargetOs::LinuxX86_64).unwrap();
        for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
            let error=compile(source,OptTier::O0,target).err().expect("unsupported target");
            assert_eq!(error.code,"E0902","{target:?}: {error:?}");
        }
    }
    for expr in ["std.os.sleep_ms(true)","std.os.sleep_ms()","std.os.clock_gettime(0)","std.os.clock_gettime(true)"] {
        let src=format!("fn main()->int {{ let r={expr}\nreturn 0 }}");
        assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");
    }
    assert!(golda::std_catalog::find_module("os").unwrap().exported_consts.contains(&"CLOCK_REALTIME"));
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn realtime_matches_independent_wall_clock_and_sleep_waits_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering},time::{Instant,SystemTime,UNIX_EPOCH,Duration}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-time6-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&root).unwrap();
    let src=r#"
fn main()->int {
 @comptime_assert(std.os.CLOCK_REALTIME==0)
 match std.os.sleep_ms(-1) {Err(e)=>assert(e == -22),Ok(_)=>return 1}
 match std.os.sleep_ms(2147483648) {Err(e)=>assert(e == -22),Ok(_)=>return 2}
 assert(std.os.sleep_ms(0).unwrap_or(-1)==0)
 match std.os.clock_gettime(Clock::Realtime) {
   Err(e)=>return e,
   Ok(t)=>{assert(t.nanoseconds>=0 and t.nanoseconds<1000000000)
print_int(t.seconds)
print("|")
print_int(t.nanoseconds)},
 }
 assert(std.os.sleep_ms(35).unwrap_or(-1)==0)
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let wall_before=SystemTime::now().duration_since(UNIX_EPOCH).unwrap();let before=Instant::now();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(exe))), std::path::Path::new(&(exe))).unwrap();let elapsed=before.elapsed();let wall_after=SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
        assert!(elapsed>=Duration::from_millis(30),"{tier:?}: {elapsed:?}");
        let text=String::from_utf8(out.stdout).unwrap();let (s,n)=text.split_once('|').unwrap();let actual=Duration::new(s.parse().unwrap(),n.parse().unwrap());
        assert!(actual>=wall_before && actual<=wall_after,"{tier:?}: {actual:?} not in [{wall_before:?},{wall_after:?}]");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn sleep_eintr_and_realtime_error_publication_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-time6-fault-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&root).unwrap();
    let src=r#"
fn main()->int {
 match std.os.sleep_ms(-1) {Err(e)=>assert(e == -22),Ok(_)=>return 1}
 match std.os.sleep_ms(2147483648) {Err(e)=>assert(e == -22),Ok(_)=>return 2}
 assert(std.os.sleep_ms(0).unwrap_or(-1)==0)
 match std.os.sleep_ms(1234) {Err(e)=>assert(e == -4),Ok(_)=>return 3}
 match std.os.sleep_ms(2147483647) {Err(e)=>assert(e == -4),Ok(_)=>return 4}
 let fds:[int;1]=[0]
 let interests:[PollInterest;1]=[PollInterest::Readable]
 let mut events:[int;1]=[77]
 match std.os.poll_many(&fds,&interests,&mut events,10) {Err(e)=>assert(e == -4),Ok(_)=>return 5}
 assert(events[0]==77)
 match std.os.clock_gettime(Clock::Realtime) {Err(e)=>return e,Ok(t)=>assert(t.nanoseconds>=0 and t.nanoseconds<1000000000)}
 match std.os.clock_gettime(Clock::Realtime) {Err(e)=>return e,Ok(t)=>assert(t.seconds == -1 and t.nanoseconds==500000000)}
 match std.os.clock_gettime(Clock::Realtime) {Err(e)=>assert(e == -22),Ok(_)=>return 6}
 match std.os.clock_gettime(Clock::Monotonic) {Err(e)=>assert(e == -22),Ok(_)=>return 7}
 let mut output:[u8;16]=[u8(91);16]
 assert(host_clock_read(0,&mut output)==-5)
 for i in 0..16 {assert(output[i]==91)}
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));let report=root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_time_fault.py")).arg(&report).arg(&exe).output().unwrap();
        assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
        let stats=std::fs::read_to_string(report).unwrap();
        assert!(stats.contains("\"calls\": {\"clock_gettime\": 6, \"ppoll\": 4}"),"{tier:?}: {stats}");
        assert!(stats.contains("\"injected\": {\"clock_gettime\": 2, \"ppoll\": 3}"),"{tier:?}: {stats}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn poll_many_empty_maximum_and_aliased_output_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-poll6-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&root).unwrap();
    let src=r#"
fn main()->int {
 let fds:[int;65]=[2000000000;65]
 let interests:[PollInterest;65]=[PollInterest::Readable;65]
 let mut out:[int;65]=[77;65]
 match std.os.poll_many(&fds,&interests,&mut out,0) {Err(e)=>assert(e == -22),Ok(_)=>return 1}
 assert(out[0]==77 and out[64]==77)
 let f:&[int]=&fds
 let i:&[PollInterest]=&interests
 let v:&mut[int]=&mut out
 assert(std.os.poll_many(f.slice(0,0),i.slice(0,0),v.slice(0,0),0).unwrap_or(-1)==0)
 assert(v[0]==77)
 assert(std.os.poll_many(f.slice(0,64),i.slice(0,64),v.slice(0,64),0).unwrap_or(-1)==64)
 for n in 0..64 { assert((v[n] & std.os.POLLNVAL)!=0) }
 assert(v[64]==77)
 let mut aliased:[int;1]=[2000000000]
 let interest:[PollInterest;1]=[PollInterest::Readable]
 assert(std.os.poll_many(&aliased,&interest,&mut aliased,0).unwrap_or(-1)==1)
 assert((aliased[0] & std.os.POLLNVAL)!=0)
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(exe))), std::path::Path::new(&(exe))).unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn scheduler_and_checked_poll_observe_the_same_live_fd_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-poll-scheduler-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&root).unwrap();
    let src=r#"
fn main()->int {
 let fd=std.fs.host_open("/dev/zero",0)
 assert(fd>=0)
 let future=std.io.io_future(fd)
 assert(std.sched.poll(&future)==0)
 let checked=std.os.poll_one(fd,PollInterest::Readable,0).unwrap_or(new PollResult {ready:-1,events:-1})
 assert(checked.ready==1 and (checked.events & std.os.POLLIN)!=0)
 assert(std.sched.io_poll(0)==1)
 assert(std.sched.poll(&future)==1 and std.sched.value(&future)==1)
 std.sched.free(future)
 assert(std.os.close(fd).unwrap_or(-1)==0)
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(exe))), std::path::Path::new(&(exe))).unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn scheduler_preserves_socket_descriptor_across_poll_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let src=r#"
fn main()->int {
 match std.os.socket_pair() {
  Err(e)=>return e,
  Ok(pair)=>{
   let reader=pair.second
   let future=std.io.io_future(reader.value)
   let byte:[u8;1]=[u8(42)]
   assert(std.os.socket_send(pair.first,&byte,0,1).unwrap_or(-1)==1)
   assert(std.sched.io_poll(0)==1)
   std.sched.free(future)
   let mut buf:[u8;1]=[u8(0)]
   match std.os.socket_recv(reader,&mut buf,0,1) { Err(e)=>return e, Ok(r)=>assert(r.count==1 and buf[0]==42) }
   assert(std.os.socket_close(pair.first).unwrap_or(-1)==0)
   assert(std.os.socket_close(reader).unwrap_or(-1)==0)
  },
 }
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=std::env::temp_dir().join(format!("golda-sched-socket-{}-{tier:?}",std::process::id()));
        std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);
        assert_eq!(out.status.code(),Some(0),"{tier:?}: stdout={:?}, {}",out.stdout,String::from_utf8_lossy(&out.stderr));
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn legacy_scheduler_poll_hides_eintr_and_leaves_future_pending(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-sched-eintr-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&root).unwrap();
    let src=r#"
fn main()->int {
 let future=std.io.io_future(0)
 assert(std.sched.io_poll(100)==0)
 assert(std.sched.poll(&future)==0)
 std.sched.free(future)
 return 0
}
"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));let report=root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_scheduler_eintr_fault.py")).arg(&report).arg(&exe).output().unwrap();
        assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
        let stats=std::fs::read_to_string(report).unwrap();
        assert!(stats.contains("\"calls\": {\"ppoll\": 1}"),"{tier:?}: {stats}");
        assert!(stats.contains("\"injected\": {\"ppoll\": 1}"),"{tier:?}: {stats}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[path = "support/spawn.rs"]
mod spawn;
