#![forbid(unsafe_code)]
use golda::ast::{OptTier, TargetOs};
const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];
fn compile(source: &str, tier: OptTier, target: TargetOs) -> Result<golda::BuildArtifact, golda::diag::Diagnostic> {
    golda::compile_source_with_options(source, target, golda::cpu::CpuFeatures::baseline(), tier, None)
}
#[test]
fn new_path_wrappers_are_individually_linux_x86_only() {
    for expression in [
        "std.os.create_new_bytes(&p)", "std.os.rename_new_bytes(&p,&p)",
        "std.os.mkdir_bytes(&p,448)", "std.os.unlink_bytes(&p)",
        "std.os.remove_dir_bytes(&p)", "std.os.lstat_raw(&p,&mut out)",
    ] {
        let source = format!("fn main()->int {{ let p:[u8;1]=[u8(65)]\nlet mut out:[u8;144]=[u8(0);144]\nlet result={expression}\nreturn 0 }}");
        compile(&source, OptTier::O0, TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{expression}: {e:?}"));
        for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
            let error = compile(&source, OptTier::O0, target).err().expect("unsupported target");
            assert_eq!(error.code, "E0902", "{target:?} {expression}: {error:?}");
        }
    }
}

#[cfg(all(target_os="linux", target_arch="x86_64"))]
#[test]
fn byte_path_mutations_and_metadata_all_optimization_tiers() {
    use std::{os::unix::{ffi::OsStrExt,fs::{symlink,PermissionsExt}},process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-stage4-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir(&root).unwrap();
    for tier in TIERS {
        let base=root.join(format!("case-{tier:?}"));
        let f=base.join(std::ffi::OsStr::from_bytes(b"file-\xff"));
        let g=base.join("second"); let h=base.join("renamed"); let link=root.join(format!("link-{tier:?}"));
        symlink(&f,&link).unwrap();
        let literal=|path:&std::path::Path| path.as_os_str().as_bytes().iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");
        let source=format!(r#"
fn check_invalid_paths(renamed: &[u8], first: &[u8])->int {{
 let invalid:[u8;3]=[u8(65),u8(0),u8(66)]
 let long:[u8;4096]=[u8(65);4096]
 let mut failed:[u8;144]=[u8(91);144]
 match std.os.lstat_raw(&invalid,&mut failed) {{ Err(e)=>assert(e == -22), Ok(_)=>return 5 }}
 assert(failed[0]==91 and failed[143]==91)
 match std.os.create_new_bytes(&long) {{ Err(e)=>assert(e == -36), Ok(_)=>return 6 }}
 match std.os.rename_new_bytes(&invalid,renamed) {{ Err(e)=>assert(e == -22), Ok(_)=>return 7 }}
 match std.os.rename_new_bytes(renamed,&invalid) {{ Err(e)=>assert(e == -22), Ok(_)=>return 10 }}
 let mut short:[u8;143]=[u8(88);143]
 match std.os.lstat_raw(renamed,&mut short) {{ Err(e)=>assert(e == -22), Ok(_)=>return 11 }}
 assert(short[0]==88 and short[142]==88)
 match std.os.lstat_raw(first,&mut failed) {{ Err(e)=>assert(e == -2), Ok(_)=>return 12 }}
 assert(failed[0]==91 and failed[143]==91)
 return 0
}}
fn main()->int {{
 let dir:[u8;{dl}]=[{d}]
 let first:[u8;{fl}]=[{f}]
 let second:[u8;{gl}]=[{g}]
 let renamed:[u8;{hl}]=[{h}]
 let link:[u8;{ll}]=[{l}]
 match std.os.mkdir_bytes(&dir,512) {{ Err(e)=>assert(e == -22), Ok(_)=>return 1 }}
 match std.os.mkdir_bytes(&dir,-1) {{ Err(e)=>assert(e == -22), Ok(_)=>return 9 }}
 assert(std.os.mkdir_bytes(&dir,448).unwrap_or(-1)==0)
 let a=std.os.create_new_bytes(&first).unwrap_or(-1)
 assert(a>=0)
 let bytes:[u8;3]=[u8(1),u8(0),u8(255)]
 assert(std.os.write_some(a,&bytes,0,3).unwrap_or(-1)==3)
 assert(std.os.close(a).unwrap_or(-1)==0)
 match std.os.create_new_bytes(&first) {{ Err(e)=>assert(e == -17), Ok(_)=>return 2 }}
 match std.os.create_new_bytes(&link) {{ Err(e)=>assert(e == -17), Ok(_)=>return 3 }}
 let b=std.os.create_new_bytes(&second).unwrap_or(-1)
 assert(b>=0)
 assert(std.os.close(b).unwrap_or(-1)==0)
 match std.os.rename_new_bytes(&first,&second) {{ Err(e)=>assert(e == -17), Ok(_)=>return 4 }}
 assert(std.os.rename_new_bytes(&first,&renamed).unwrap_or(-1)==0)
 let mut record:[u8;144]=[u8(91);144]
 assert(std.os.lstat_raw(&link,&mut record).unwrap_or(-1)==144)
 assert((i64(record[25]) & 240)==160)
 assert(check_invalid_paths(&renamed,&first)==0)
 match std.os.remove_dir_bytes(&dir) {{ Err(e)=>assert(e == -39), Ok(_)=>return 8 }}
 assert(std.os.unlink_bytes(&renamed).unwrap_or(-1)==0)
 assert(std.os.unlink_bytes(&second).unwrap_or(-1)==0)
 assert(std.os.remove_dir_bytes(&dir).unwrap_or(-1)==0)
 assert(std.os.unlink_bytes(&link).unwrap_or(-1)==0)
 return 0
}}
"#,dl=base.as_os_str().as_bytes().len(),d=literal(&base),fl=f.as_os_str().as_bytes().len(),f=literal(&f),gl=g.as_os_str().as_bytes().len(),g=literal(&g),hl=h.as_os_str().as_bytes().len(),h=literal(&h),ll=link.as_os_str().as_bytes().len(),l=literal(&link));
        let artifact=compile(&source,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let executable=root.join(format!("exec-{tier:?}"));
        std::fs::write(&executable,artifact.bytes).unwrap();
        std::fs::set_permissions(&executable,std::fs::Permissions::from_mode(0o700)).unwrap();
        let output=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&executable))), std::path::Path::new(&(&executable))).unwrap();
        assert_eq!(output.status.code(),Some(0),"{tier:?}: stderr={}",String::from_utf8_lossy(&output.stderr));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(all(target_os="linux", target_arch="x86_64"))]
#[test]
fn path_eintr_retry_policy_all_tiers() {
    use std::{os::unix::{ffi::OsStrExt,fs::PermissionsExt},process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT: AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-stage4-eintr-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir(&root).unwrap();
    for tier in TIERS {
        let dir=root.join(format!("dir-{tier:?}"));
        let from=dir.join("from"); let to=dir.join("to");
        let literal=|p:&std::path::Path|p.as_os_str().as_bytes().iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");
        let source=format!(r#"
fn main()->int {{
 let dir:[u8;{dl}]=[{d}]
 let from:[u8;{fl}]=[{f}]
 let to:[u8;{tl}]=[{t}]
 match std.os.mkdir_bytes(&dir,448) {{ Err(e)=>assert(e == -4), Ok(_)=>return 1 }}
 assert(std.os.mkdir_bytes(&dir,448).unwrap_or(-1)==0)
 let fd=std.os.create_new_bytes(&from).unwrap_or(-1)
 assert(fd>=0)
 assert(std.os.close(fd).unwrap_or(-1)==0)
 let mut stat:[u8;144]=[u8(0);144]
 assert(std.os.lstat_raw(&from,&mut stat).unwrap_or(-1)==144)
 match std.os.rename_new_bytes(&from,&to) {{ Err(e)=>assert(e == -4), Ok(_)=>return 2 }}
 assert(std.os.rename_new_bytes(&from,&to).unwrap_or(-1)==0)
 match std.os.unlink_bytes(&to) {{ Err(e)=>assert(e == -4), Ok(_)=>return 3 }}
 assert(std.os.unlink_bytes(&to).unwrap_or(-1)==0)
 assert(std.os.remove_dir_bytes(&dir).unwrap_or(-1)==0)
 return 0
}}
"#,dl=dir.as_os_str().as_bytes().len(),d=literal(&dir),fl=from.as_os_str().as_bytes().len(),f=literal(&from),tl=to.as_os_str().as_bytes().len(),t=literal(&to));
        let exe=root.join(format!("exe-{tier:?}")); let report=root.join(format!("report-{tier:?}.json"));
        let artifact=compile(&source,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        std::fs::write(&exe,artifact.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let output=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_file_eintr_fault.py")).arg(&report).arg(&exe).output().unwrap();
        assert_eq!(output.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&output.stderr));
        let stats=std::fs::read_to_string(report).unwrap();
        assert!(stats.contains("\"calls\": {\"openat\": 2, \"newfstatat\": 2, \"mkdir\": 2, \"unlinkat\": 3, \"renameat2\": 2}"),"{tier:?}: {stats}");
        assert!(stats.contains("\"injected\": {\"openat\": 1, \"newfstatat\": 1, \"mkdir\": 1, \"unlinkat\": 1, \"renameat2\": 1}"),"{tier:?}: {stats}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(all(target_os="linux", target_arch="x86_64"))]
#[test]
fn write_all_reports_real_partial_progress_and_zero_write_all_tiers() {
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-stage4-partial-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir(&root).unwrap();
    let source=r#"
fn main()->int {
 let data:[u8;4]=[u8(65),u8(66),u8(67),u8(68)]
 match std.os.write_all(1,&data,0,4) {
   WriteAllResult::Failed(done,errno)=>assert(done==2 and errno == -11),
   WriteAllResult::Complete(_) => return 1,
 }
 match std.os.write_all(1,&data,0,4) {
   WriteAllResult::Failed(done,errno)=>assert(done==0 and errno == -5),
   WriteAllResult::Complete(_) => return 2,
 }
 return 0
}
"#;
    for tier in TIERS {
        let exe=root.join(format!("exe-{tier:?}"));let report=root.join(format!("report-{tier:?}.json"));
        let artifact=compile(source,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        std::fs::write(&exe,artifact.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let output=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_write_progress_fault.py")).arg(&report).arg(&exe).output().unwrap();
        assert_eq!(output.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout,b"AB","{tier:?}");
        let stats=std::fs::read_to_string(report).unwrap();
        assert!(stats.contains("\"calls\": {\"write\": 3}"),"{tier:?}: {stats}");
        assert!(stats.contains("\"injected\": {\"write\": 2}"),"{tier:?}: {stats}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn path_wrapper_type_checks_fail_closed() {
    for expression in [
        "std.os.create_new_bytes(7)",
        "std.os.rename_new_bytes(&p,7)",
        "std.os.mkdir_bytes(&p,true)",
        "std.os.lstat_raw(&p,&p)",
        "std.os.lstat_raw(&p,&mut words)",
    ] {
        let source=format!("fn main()->int {{ let p:[u8;1]=[u8(1)]\nlet mut words:[int;144]=[0;144]\nlet r={expression}\nreturn 0 }}");
        assert!(compile(&source,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"accepted {expression}");
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn writing_to_closed_pipe_can_terminate_with_sigpipe() {
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let exe=std::env::temp_dir().join(format!("golda-stage4-sigpipe-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    let source=r#"fn main()->int {
      let bytes:[u8;1]=[u8(65)]
      let result=std.os.write_some(1,&bytes,0,1)
      return 99
    }"#;
    for tier in TIERS {
        let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();
        std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        // No reader exists before the program starts; explicitly restore SIGPIPE
        // to default in the Golda child, independently of the test runner.
        let script="import os,signal,subprocess,sys\nr,w=os.pipe()\nos.close(r)\np=subprocess.Popen([sys.argv[1]],stdout=w,preexec_fn=lambda: signal.signal(signal.SIGPIPE, signal.SIG_DFL))\nos.close(w)\nsys.exit(0 if p.wait()==-signal.SIGPIPE else 1)";
        let output=Command::new("python3").arg("-c").arg(script).arg(&exe).output().unwrap();
        assert!(output.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&output.stderr));
    }
    std::fs::remove_file(exe).unwrap();
}

#[path = "support/spawn.rs"]
mod spawn;
