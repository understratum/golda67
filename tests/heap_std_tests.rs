#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};

const LAYOUT: &str = include_str!("heap_layout.gld");

#[test]
fn checked_layouts_verify_on_linux_windows_and_bare_metal() {
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let artifact=golda::compile_source_with_options(LAYOUT,target,CpuFeatures::baseline(),tier,None)
                .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
            golda::sir_verify::verify_program(&artifact.program).unwrap();
            golda::sir_verify::verify_target(&artifact.program,target).unwrap();
            #[cfg(all(target_os="linux",target_arch="x86_64"))]
            if matches!(target,TargetOs::LinuxX86_64) {
                use std::{fs,os::unix::fs::PermissionsExt,process::Command};
                let path=std::env::temp_dir().join(format!("golda-heap-test-{}-{tier:?}",std::process::id()));
                fs::write(&path,&artifact.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
                let result=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
                assert_eq!(result.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&result.stderr));
            }
        }
    }
}

#[test]
fn namespaced_owners_keep_existing_safety_checks() {
    let valid="fn main()->int { let mut s:[int;1]=[0]\nlet b=std.heap.try_alloc(4,&mut s)\nstd.heap.buf_write(b,0,7)\nlet n=std.heap.buf_len(b)\nlet v=std.heap.buf_read(b,0,0)\nstd.heap.free(b)\nreturn n+v-11 }";
    let bad="fn main()->int { let b=std.heap.alloc(4)\nstd.heap.free(b)\nreturn std.heap.buf_len(b) }";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        golda::compile_source_with_options(valid,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        assert!(golda::compile_source_with_options(bad,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).is_err());
        let error=golda::compile_source_with_options(valid,TargetOs::BareMetalX86_64,CpuFeatures::baseline(),tier,None).err().expect("bare metal must reject the OS-backed resize helper");
        assert_eq!(error.code,"E0902");
    }
}

#[test]
fn fallible_owner_success_and_failure_preserve_ownership() {
    let src=include_str!("heap_owned.gld");
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64] {
            let artifact=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None).unwrap();
            golda::sir_verify::verify_program(&artifact.program).unwrap();
            #[cfg(all(target_os="linux",target_arch="x86_64"))]
            if matches!(target,TargetOs::LinuxX86_64) {
                use std::{fs,os::unix::fs::PermissionsExt,process::Command};
                let path=std::env::temp_dir().join(format!("golda-heap-owned-{}-{tier:?}",std::process::id()));
                fs::write(&path,&artifact.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
                let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
                assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
            }
        }
        let err=golda::compile_source_with_options(src,TargetOs::BareMetalX86_64,CpuFeatures::baseline(),tier,None).err().unwrap();
        assert_eq!(err.code,"E0902");
    }
}

#[test]
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn checked_arithmetic_matches_wider_integer_oracle() {
    use std::{fs,os::unix::fs::PermissionsExt,process::Command};
    let values=[0i64,1,2,3,7,8,15,16,4095,4096,4097,i64::MAX/2,i64::MAX-1,i64::MAX];
    let mut src=String::from("fn main()->int {\n");
    let reference=|x:i128| if x>i64::MAX as i128 {-1} else {x as i64};
    for &a in &values { for &b in &[0i64,1,2,7,8,4096,i64::MAX] {
        let add=reference(a as i128+b as i128); let mul=reference(a as i128*b as i128);
        src+=&format!("assert(std.heap.checked_add(black_box({a}),black_box({b}))=={add})\nassert(std.heap.checked_mul(black_box({a}),black_box({b}))=={mul})\n");
    }}
    for &a in &values {for &align in &[1i64,2,8,4096] {
        let expected=reference(((a as i128)+(align as i128)-1)&!((align as i128)-1));
        src+=&format!("assert(std.heap.checked_align_up(black_box({a}),black_box({align}))=={expected})\n");
    }}
    src+="return 0 }";
    for tier in [OptTier::O0,OptTier::O3] {
        let artifact=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        let path=std::env::temp_dir().join(format!("golda-heap-oracle-{}-{tier:?}",std::process::id()));
        fs::write(&path,&artifact.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
        let result=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
        assert_eq!(result.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&result.stderr));
    }
}

#[path = "support/spawn.rs"]
mod spawn;
