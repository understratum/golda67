#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
fn compile(source:&str,target:TargetOs,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{
    golda::compile_source_with_options(source,target,CpuFeatures::baseline(),tier,None)
}
const SETUP:&str="let a=std.mem.freelist_allocator()\nlet mut x:[int;15]=[0;15]\nlet mut y:[int;15]=[0;15]\nassert(std.mem.region_init(a,&mut x,4)==0)\nassert(std.mem.region_init(a,&mut y,4)==0)\nlet t=std.mem.region_alloc(a,&mut x,1)\n";
#[test]
fn locally_known_ticket_cannot_be_used_with_a_distinct_backing(){
    for call in ["std.mem.region_free(a,&mut y,t)","std.mem.region_size(a,&y,t)","std.mem.region_read_or(a,&y,t,0,-1)","std.mem.region_write(a,&mut y,t,0,9)","std.mem.region_resize(a,&mut y,t,2)"] {
        let source=format!("fn main()->int {{\n{SETUP}\nreturn {call}\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let e=compile(&source,target,tier).err().expect("known cross-region ticket accepted");
            assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?} {tier:?} {e:?}");
        }}
    }
}
#[test]
fn original_region_and_a_copied_ticket_remain_usable(){
    let source=format!("fn main()->int {{\n{SETUP}\nlet copy=t\nassert(std.mem.region_write(a,&mut x,copy,0,9)==0)\nreturn std.mem.region_free(a,&mut x,t)\n}}");
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        compile(&source,TargetOs::LinuxX86_64,tier).unwrap_or_else(|e|panic!("{tier:?} {e:?}"));
    }
}

#[test]
fn identity_wrappers_preserve_known_ticket_origins(){
    let header="fn identity(x:int)->int { return x }\nfn twice(x:int)->int { return identity(identity(x)) }\n";
    for (storage,should_fail) in [("x",false),("y",true)] {
        let source=format!("{header}fn main()->int {{\n{SETUP}\nlet copy=twice(t)\nreturn std.mem.region_write(a,&mut {storage},copy,0,9)\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,target,tier);
            if should_fail {let e=result.err().expect("identity wrapper erased known origin");assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?} {tier:?} {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{target:?} {tier:?} {e:?}"));}
        }}
    }
}

#[test]
fn distinct_known_regions_in_one_backing_have_distinct_ticket_origins(){
    let header="fn identity(x:int)->int {return x}\n";
    for (view,should_fail) in [("s.slice(0,15)",false),("s.slice(15,30)",true)] {
        let source=format!("{header}fn main()->int {{\nlet a=std.mem.freelist_allocator()\nlet mut backing:[int;30]=[0;30]\nlet s=&mut backing\nassert(std.mem.region_init(a,s.slice(0,15),4)==0)\nassert(std.mem.region_init(a,s.slice(15,30),4)==0)\nlet t=identity(std.mem.region_alloc(a,s.slice(0,15),1))\nreturn std.mem.region_write(a,{view},t,0,9)\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,target,tier);
            if should_fail {let e=result.err().expect("known different offsets accepted");assert!(e.title.contains("region ticket belongs to a different local backing object or offset"),"{target:?} {tier:?} {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{target:?} {tier:?} {e:?}"));}
        }}
    }
}

#[test]
fn untracked_large_offsets_do_not_produce_false_provenance_errors(){
    // Offsets beyond the compact diagnostic encoding are unknown, not proof
    // that regions match or differ. This is deliberately not a safety claim.
    let source="fn main()->int {\nlet a=std.mem.freelist_allocator()\nlet mut backing:[int;330]=[0;330]\nlet s=&mut backing\nassert(std.mem.region_init(a,s.slice(300,315),4)==0)\nlet t=std.mem.region_alloc(a,s.slice(300,315),1)\nreturn std.mem.region_write(a,s.slice(300,315),t,0,9)\n}";
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        compile(source,target,OptTier::O0).unwrap_or_else(|e|panic!("{target:?} {e:?}"));
    }
}

#[test]
fn zeroed_allocation_preserves_ticket_diagnostics() {
    let source=format!("fn main()->int {{\n{SETUP}\nlet z=std.mem.region_alloc_zeroed(a,&mut x,1)\nreturn std.mem.region_write(a,&mut y,z,0,9)\n}}");
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let e=compile(&source,target,OptTier::O0).err().expect("wrong region accepted");
        assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?} {e:?}");
    }
}
