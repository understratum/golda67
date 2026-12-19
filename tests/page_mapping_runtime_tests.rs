#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
const CLEANUP_HELPER:&str=r#"
fn unmap_wrapper(mapping: MappedPages, status: &mut [int]) -> PageUnmapResult {
    return std.mem.unmap_pages(mapping, status)
}
fn cleanup_pages(mapping: MappedPages, status: &mut [int]) -> int {
    match unmap_wrapper(mapping, status) {
        PageUnmapResult::Unmapped => return 0,
        PageUnmapResult::Failed(recovered, errno) => return 1 + cleanup_pages(recovered, status),
    }
    return 0
}
"#;
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{
    let source=format!("{CLEANUP_HELPER}\n{src}");
    golda::compile_source_with_options(&source,target,CpuFeatures::baseline(),tier,None)
}

#[test]
fn page_mapping_intrinsics_are_checked_and_linux_only(){
    for f in [StdFn::MapPages,StdFn::ProtectPages,StdFn::UnmapPages,StdFn::DropEmptyMappedPages,StdFn::MappedLen,StdFn::MappedRead,StdFn::MappedWrite] {
        assert!(f.requires_linux_host());
        assert!(!f.is_pure());
        assert!(f.x86_runtime_supported());
    }
    assert!(StdFn::resolve(Some("mem"), "madvise").is_none());
    assert!(StdFn::resolve(Some("vm"), "madvise").is_none());
    let os = golda::std_catalog::find_module("os").expect("std.os catalog exists");
    assert!(os.exported_consts.contains(&"SYS_MADVISE"));
    assert!(golda::std_catalog::catalog_mangled_const("os", "SYS_MADVISE").is_some());
    for (src,code) in [
        ("fn main()->int { let mut s:[int;1]=[0]\nlet m=std.mem.map_pages(1,&mut s)\nassert(cleanup_pages(m,&mut s)==0)\nreturn 0 }",None),
        ("fn main()->int { let mut s:[int;1]=[0]\nlet m=std.mem.map_pages(0,&mut s)\nlet n=m\nreturn 0 }",Some("E0202")),
        ("fn main()->int { let mut s:[int;1]=[0]\nlet m=std.mem.map_pages(1,&mut s)\nlet n=m\nreturn 0 }",Some("E0202")), 
    ] {
        let result=compile(src,OptTier::O0,TargetOs::LinuxX86_64);
        if let Some(code)=code { assert_eq!(result.err().unwrap().code,code,"{src}"); } else { result.unwrap(); }
    }
    for source in [
        "fn main()->int { let mut s:[int;1]=[0]\nlet mapping=std.mem.map_pages(1,&mut s)\nlet next=std.mem.protect_pages(mapping,std.mem.PageAccess.Read,&mut s)\nreturn std.mem.mapped_len(mapping) }",
        "fn main()->int { let mut s:[int;1]=[0]\nlet mapping=std.mem.map_pages(1,&mut s)\nlet once=std.mem.unmap_pages(mapping,&mut s)\nlet twice=std.mem.unmap_pages(mapping,&mut s)\nreturn 0 }",
    ] {
        let err=compile(source,OptTier::O0,TargetOs::LinuxX86_64).err().expect("linear misuse should fail");
        assert!(err.code=="E0201" || err.code=="E0202", "{}",err.code);
    }
    let non_linux="fn main()->int { let mut s:[int;1]=[0]\nlet m=std.mem.map_pages(1,&mut s)\nlet m=std.mem.protect_pages(m,std.mem.PageAccess.Read,&mut s)\nlet n=std.mem.mapped_len(m)\nlet b=std.mem.mapped_read(m,0)\nlet w=std.mem.mapped_write(m,0,1)\nlet m=std.mem.protect_pages(m,std.mem.PageAccess.ReadWrite,&mut s)\nassert(cleanup_pages(m,&mut s)==0)\nreturn 0 }";
    for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let error=compile(non_linux,OptTier::O0,target).err().expect("page API must be gated");
        assert_eq!(error.code,"E0902","{target:?}: {error:?}");
    }
}

#[test]
fn aarch64_and_riscv64_emit_typed_page_mapping_elfs(){
    // This is cross-compilation evidence only. Native execution is covered on
    // x86-64; these ELF files are not reported as run on foreign machines.
    let src=r#"
fn main()->int {
    let mut status:[int;1]=[0]
    let mapping=std.mem.map_pages(64,&mut status)
    let mapping=std.mem.protect_pages(mapping,std.mem.PageAccess.ReadWrite,&mut status)
    std.mem.mapped_write(mapping,0,165)
    std.mem.mapped_read(mapping,0)
    return cleanup_pages(mapping,&mut status)
}
"#;
    let targets=[
        (TargetOs::LinuxAarch64,183u16,include_bytes!("../runtime/linux_page_mapping_aarch64.text").as_slice()),
        (TargetOs::LinuxRiscv64,243u16,include_bytes!("../runtime/linux_page_mapping_riscv64.text").as_slice()),
    ];
    for (target,machine,helpers) in targets {
        for tier in TIERS {
            let artifact=compile(src,tier,target).unwrap_or_else(|e|panic!("{target:?} {tier:?}: {e:?}"));
            assert_eq!(u16::from_le_bytes([artifact.bytes[18],artifact.bytes[19]]),machine,"wrong ELF machine for {target:?}");
            assert!(artifact.bytes.windows(helpers.len()).any(|window|window==helpers),"{target:?} {tier:?} ELF omitted its ABI page helpers");
        }
    }
}

#[test]
fn tagged_unmap_result_requires_handling_and_transfers_failed_owner_once(){
    let ignored = r#"
fn main()->int {
    let mut status:[int;1]=[0]
    let mapping=std.mem.map_pages(1,&mut status)
    let result=PageUnmapResult::Failed(mapping,-5)
    match result {
        PageUnmapResult::Unmapped => return 0,
        PageUnmapResult::Failed(_,errno) => return errno,
    }
}
"#;
    assert_eq!(compile(ignored,OptTier::O0,TargetOs::LinuxX86_64).err().unwrap().code,"E0202");

    let reused = r#"
fn main()->int {
    let mut status:[int;1]=[0]
    let mapping=std.mem.map_pages(1,&mut status)
    let result=PageUnmapResult::Failed(mapping,-5)
    match result {
        PageUnmapResult::Unmapped => {},
        PageUnmapResult::Failed(owner,errno) => { assert(errno==-5); assert(cleanup_pages(owner,&mut status)==0) },
    }
    match result {
        PageUnmapResult::Unmapped => return 0,
        PageUnmapResult::Failed(owner,errno) => return cleanup_pages(owner,&mut status),
    }
}
"#;
    assert_eq!(compile(reused,OptTier::O0,TargetOs::LinuxX86_64).err().unwrap().code,"E0201");
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn anonymous_mapping_protection_bounds_and_cleanup_native(){
    use std::{os::unix::fs::PermissionsExt,path::PathBuf,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let src=r#"
fn main()->int {
    let mut status:[int;1]=[77]
    let mapping=std.mem.map_pages(1,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_len(mapping)==1)
    assert(std.mem.mapped_read(mapping,0)==0)
    assert(std.mem.mapped_write(mapping,0,165)==0)
    assert(std.mem.mapped_read(mapping,0)==165)
    assert(std.mem.mapped_read(mapping,-1)==-22)
    assert(std.mem.mapped_read(mapping,1)==-22)
    assert(std.mem.mapped_write(mapping,-1,3)==-22)
    assert(std.mem.mapped_write(mapping,0,-1)==-22)
    assert(std.mem.mapped_write(mapping,0,256)==-22)
    let mapping=std.mem.protect_pages(mapping,std.mem.PageAccess.Read,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_read(mapping,0)==165)
    assert(std.mem.mapped_write(mapping,0,3)==-13)
    let mapping=std.mem.protect_pages(mapping,std.mem.PageAccess.None,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_read(mapping,0)==-13)
    assert(std.mem.mapped_write(mapping,0,3)==-13)
    let mapping=std.mem.protect_pages(mapping,std.mem.PageAccess.ReadWrite,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_write(mapping,0,3)==0)
    assert(std.mem.mapped_write(mapping,1,3)==-22)
    assert(cleanup_pages(mapping,&mut status)==0)
    assert(status[0]==0)
    let empty=std.mem.map_pages(0,&mut status)
    assert(status[0]==-22)
    assert(cleanup_pages(empty,&mut status)==0)
    assert(status[0]==0)
    let invalid=std.mem.map_pages(-1,&mut status)
    assert(status[0]==-22)
    assert(cleanup_pages(invalid,&mut status)==0)
    let overflow=std.mem.map_pages(9223372036854775807,&mut status)
    assert(status[0]==-75)
    assert(cleanup_pages(overflow,&mut status)==0)
    let os_failure=std.mem.map_pages(1152921504606846976,&mut status)
    assert(status[0]==-12)
    assert(cleanup_pages(os_failure,&mut status)==0)
    let boundary=std.mem.map_pages(4096,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_len(boundary)==4096)
    assert(std.mem.mapped_write(boundary,4095,255)==0)
    assert(std.mem.mapped_read(boundary,4095)==255)
    assert(cleanup_pages(boundary,&mut status)==0)
    assert(status[0]==0)
    let over_boundary=std.mem.map_pages(4097,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_len(over_boundary)==4097)
    assert(std.mem.mapped_write(over_boundary,4096,255)==0)
    assert(std.mem.mapped_read(over_boundary,4096)==255)
    let over_boundary=std.mem.protect_pages(over_boundary,std.mem.PageAccess.Read,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_read(over_boundary,4096)==255)
    assert(std.mem.mapped_write(over_boundary,4096,1)==-13)
    let over_boundary=std.mem.protect_pages(over_boundary,std.mem.PageAccess.ReadWrite,&mut status)
    assert(status[0]==0)
    assert(std.mem.mapped_write(over_boundary,4096,1)==0)
    assert(cleanup_pages(over_boundary,&mut status)==0)
    assert(status[0]==0)
    let recoverable=std.mem.map_pages(1,&mut status)
    match PageUnmapResult::Failed(recoverable,-5) {
        PageUnmapResult::Unmapped => return 91,
        PageUnmapResult::Failed(recovered,errno) => {
            assert(errno==-5)
            assert(cleanup_pages(recovered,&mut status)==0)
        },
    }
    return 0
}"#;
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let path=std::env::temp_dir().join(format!("golda_page_map_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::write(&path,&art.bytes).unwrap();
        std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
        let output=Command::new(&path).output().unwrap();
        let _=std::fs::remove_file(PathBuf::from(&path));
        assert_eq!(output.status.code(),Some(0),"tier={tier:?}, stdout={:?}, stderr={:?}",output.stdout,output.stderr);
    }
}

#[test]
fn mapping_signatures_reject_wrong_status_and_access_types(){
    for expression in [
        "std.mem.map_pages(1,0)",
        "std.mem.map_pages(1,&[0])",
        "std.mem.protect_pages(std.mem.map_pages(1,&mut status),7,&mut status)",
        "std.mem.mapped_read(std.mem.map_pages(1,&mut status),-1)",
    ] {
        let src=format!("fn main()->int {{ let mut status:[int;1]=[0]\nreturn {expression} }}");
        assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expression}");
    }
}

#[test]
fn memory_oracles_reject_os_mapping_intrinsics(){
    use golda::ast::{SirExpr,SirStmt};
    let mut p=golda::compile_to_sir_with_tier("fn main()->int { return 0 }",OptTier::O0).unwrap();
    p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::MapPages,args:vec![SirExpr::Int(1),SirExpr::Int(1)]}))];
    assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));
    assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
}

