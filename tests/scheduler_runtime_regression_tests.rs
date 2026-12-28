#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};

const SOURCE:&str=r#"
fn main()->int {
    let a=std.sched.spawn(black_box(7),11)
    let cancelled=std.sched.cancel(a)
    std.sched.free(cancelled)
    let b=std.sched.spawn(black_box(3),22)
    let c=std.io.io_future(-1)
    assert(std.sched.run()==3)
    assert(std.sched.poll(&b)==1 and std.sched.value(&b)==22)
    assert(std.sched.poll(&c)==0)
    std.sched.free(b)
    std.sched.free(c)
    return 0
}
"#;

#[test]
fn run_completes_multistep_work_but_keeps_io_pending_after_cancel() {
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
            let art=golda::compile_source_with_options(SOURCE,target,CpuFeatures::baseline(),tier,None)
                .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
            golda::sir_verify::verify_program(&art.program).unwrap();
            golda::sir_verify::verify_target(&art.program,target).unwrap();
            #[cfg(all(target_os="linux",target_arch="x86_64"))]
            if target==TargetOs::LinuxX86_64 {
                use std::{fs,os::unix::fs::PermissionsExt,process::Command};
                let path=std::env::temp_dir().join(format!("golda-scheduler-regression-{}-{tier:?}",std::process::id()));
                fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
                let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
                assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
            }
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
