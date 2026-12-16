#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
fn compile(source:&str,target:TargetOs,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{
    golda::compile_source_with_options(source,target,CpuFeatures::baseline(),tier,None)
}
const SETUP:&str="let a=std.mem.freelist_allocator()\nlet mut x:[int;15]=[0;15]\nlet mut y:[int;15]=[0;15]\nassert(std.mem.region_init(a,&mut x,4)==0)\nassert(std.mem.region_init(a,&mut y,4)==0)\nlet t=std.mem.region_alloc(a,&mut x,1)\n";
#[test]
fn locally_known_ticket_cannot_be_used_with_a_distinct_backing(){
    for call in ["std.mem.region_free(a,&mut y,t)","std.mem.region_free_clear(a,&mut y,t)","std.mem.region_size(a,&y,t)","std.mem.region_read_or(a,&y,t,0,-1)","std.mem.region_write(a,&mut y,t,0,9)","std.mem.region_resize(a,&mut y,t,2)"] {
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

#[test]
fn forwarding_wrappers_reject_proven_cross_region_tickets() {
    let header="fn write_wrap(a:std.mem.Allocator,s:&mut [int],t:int)->int {return std.mem.region_write(a,s,t,0,9)}\nfn nested(a:std.mem.Allocator,s:&mut [int],t:int)->int {return write_wrap(a,s,t)}\n";
    for (name,region,should_fail) in [("write_wrap","x",false),("write_wrap","y",true),("nested","y",true)] {
        let source=format!("{header}fn main()->int {{\n{SETUP}\nreturn {name}(a,&mut {region},t)\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,target,tier);
            if should_fail {let e=result.err().expect("wrapper lost known ticket origin");assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?} {tier:?} {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{target:?} {tier:?} {e:?}"));}
        }}
    }
}

#[test]
fn unsupported_conditional_wrappers_are_not_treated_as_forwarding_proofs() {
    let header="fn conditional(a:std.mem.Allocator,s:&mut [int],t:int,skip:bool)->int {if skip {return 0}\nreturn std.mem.region_write(a,s,t,0,9)}\n";
    let source=format!("{header}fn main()->int {{\n{SETUP}\nreturn conditional(a,&mut y,t,true)\n}}");
    for tier in [OptTier::O0,OptTier::O3] {
        compile(&source,TargetOs::LinuxX86_64,tier).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
    }
}

#[test]
fn forwarding_wrappers_distinguish_known_offsets_of_one_object() {
    let header="fn put(a:std.mem.Allocator,s:&mut [int],t:int)->int {return std.mem.region_write(a,s,t,0,9)}\n";
    for (view,reject) in [("s.slice(0,15)",false),("s.slice(15,30)",true)] {
        let source=format!("{header}fn main()->int {{\nlet a=std.mem.freelist_allocator()\nlet mut backing:[int;30]=[0;30]\nlet s=&mut backing\nassert(std.mem.region_init(a,s.slice(0,15),4)==0)\nassert(std.mem.region_init(a,s.slice(15,30),4)==0)\nlet t=std.mem.region_alloc(a,s.slice(0,15),1)\nreturn put(a,{view},t)\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
            let result=compile(&source,target,OptTier::O0);
            if reject {let e=result.err().expect("distinct offset accepted");assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?}: {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{target:?}: {e:?}"));}
        }
    }
}

#[test]
fn allocation_forwarding_wrappers_retain_backing_identity() {
    let header="fn allocate(a:std.mem.Allocator,s:&mut [int])->int {return std.mem.region_alloc_zeroed(a,s,1)}\nfn nested_alloc(a:std.mem.Allocator,s:&mut [int])->int {return allocate(a,s)}\n";
    for (region,reject) in [("x",false),("y",true)] {
        let source=format!("{header}fn main()->int {{\n{SETUP}\nlet result=nested_alloc(a,&mut x)\nreturn std.mem.region_write(a,&mut {region},result,0,3)\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,target,tier);
            if reject {let e=result.err().expect("allocation wrapper erased origin");assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?} {tier:?}: {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{target:?} {tier:?}: {e:?}"));}
        }}
    }
}

#[test]
fn ticket_field_preserves_local_backing_diagnostic() {
    let header="struct Handle { ticket:int }\n";
    for (region,reject) in [("x",false),("y",true)] {
        let source=format!("{header}fn main()->int {{\n{SETUP}\nlet h=new Handle {{ticket:t}}\nreturn std.mem.region_write(a,&mut {region},h.ticket,0,9)\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,target,tier);
            if reject {let e=result.err().expect("aggregate field lost origin");assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?} {tier:?}: {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{target:?} {tier:?}: {e:?}"));}
        }}
    }
}

#[test]
fn forwarding_struct_arguments_preserve_ticket_diagnostic() {
    let header="struct Handle {other:int,ticket:int}\nfn write_handle(a:std.mem.Allocator,s:&mut [int],h:Handle)->int {return std.mem.region_write(a,s,h.ticket,0,9)}\nfn nested_handle(a:std.mem.Allocator,s:&mut [int],h:Handle)->int {return write_handle(a,s,h)}\n";
    for (region,reject) in [("x",false),("y",true)] {
        let source=format!("{header}fn main()->int {{\n{SETUP}\nlet h=new Handle {{other:0,ticket:t}}\nreturn nested_handle(a,&mut {region},h)\n}}");
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,target,tier);
            if reject {let e=result.err().expect("aggregate wrapper lost ticket origin");assert!(e.title.contains("region ticket belongs to a different local backing object"),"{target:?} {tier:?}: {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{target:?} {tier:?}: {e:?}"));}
        }}
    }
}

#[test]
fn mutating_wrapper_is_not_mistaken_for_a_forwarding_proof() {
    let header="struct Handle {ticket:int}\nfn replace(a:std.mem.Allocator,s:&mut [int],h:Handle,replacement:int)->int {let mut copy=h\ncopy.ticket=replacement\nreturn std.mem.region_write(a,s,copy.ticket,0,9)}\n";
    let source=format!("{header}fn main()->int {{\n{SETUP}\nlet other=std.mem.region_alloc(a,&mut y,1)\nlet h=new Handle {{ticket:t}}\nreturn replace(a,&mut y,h,other)\n}}");
    for tier in [OptTier::O0,OptTier::O3] {
        compile(&source,TargetOs::LinuxX86_64,tier).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
    }
}

#[test]
fn struct_field_forwarding_covers_every_ticket_operation() {
    for operation in [
        "std.mem.region_free(a,s,h.ticket)",
        "std.mem.region_free_clear(a,s,h.ticket)",
        "std.mem.region_size(a,s,h.ticket)",
        "std.mem.region_read_or(a,s,h.ticket,0,-1)",
        "std.mem.region_write(a,s,h.ticket,0,9)",
        "std.mem.region_resize(a,s,h.ticket,2)",
    ] {
        let header=format!("struct Handle {{other:int,ticket:int}}\nfn apply(a:std.mem.Allocator,s:&mut [int],h:Handle)->int {{return {operation}}}\n");
        for (region,reject) in [("x",false),("y",true)] {
            let source=format!("{header}fn main()->int {{\n{SETUP}\nlet h=new Handle {{other:0,ticket:t}}\nreturn apply(a,&mut {region},h)\n}}");
            let result=compile(&source,TargetOs::LinuxX86_64,OptTier::O0);
            if reject {let e=result.err().expect("cross-region struct argument accepted");assert!(e.title.contains("region ticket belongs to a different local backing object"),"{operation}: {e:?}");}
            else {result.unwrap_or_else(|e|panic!("{operation}: {e:?}"));}
        }
    }
}
