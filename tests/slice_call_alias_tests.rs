#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};

fn compile(source:&str,target:TargetOs,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{
    golda::compile_source_with_options(source,target,CpuFeatures::baseline(),tier,None)
}

const P8_TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];

fn p8_expect_ok(name:&str,source:&str){
    let mut failures=Vec::new();
    for tier in P8_TIERS{
        if let Err(e)=compile(source,TargetOs::LinuxX86_64,tier){
            eprintln!("::error title=P8 {name} {tier:?}::{} {}",e.code,e.title);
            failures.push(format!("{tier:?}: {e:?}"));
        }
    }
    assert!(failures.is_empty(),"{name}: {}",failures.join(" | "));
}

fn p8_expect_reject(name:&str,source:&str){
    let mut failures=Vec::new();
    for tier in P8_TIERS{
        match compile(source,TargetOs::LinuxX86_64,tier){
            Ok(_)=>{eprintln!("::error title=P8 {name} {tier:?}::invalid source lifetime accepted");failures.push(format!("{tier:?}: accepted"));},
            Err(error)=>if !matches!(error.code,"E0201"|"E0202"|"E0704"|"E0901"){
                eprintln!("::error title=P8 {name} {tier:?}::unexpected {} {}",error.code,error.title);
                failures.push(format!("{tier:?}: unexpected {error:?}"));
            },
        }
    }
    assert!(failures.is_empty(),"{name}: {}",failures.join(" | "));
}

fn p8_expect_e0901(name:&str,source:&str){
    let mut failures=Vec::new();
    for tier in P8_TIERS{
        match compile(source,TargetOs::LinuxX86_64,tier){
            Ok(_)=>{eprintln!("::error title=P8 {name} {tier:?}::invalid source lifetime accepted");failures.push(format!("{tier:?}: accepted"));},
            Err(error)=>if error.code!="E0901"{
                eprintln!("::error title=P8 {name} {tier:?}::unexpected {} {}",error.code,error.title);
                failures.push(format!("{tier:?}: unexpected {error:?}"));
            },
        }
    }
    assert!(failures.is_empty(),"{name}: {}",failures.join(" | "));
}
#[test]
fn ordinary_calls_can_intentionally_alias_slice_arguments(){
    let source="fn f(a: &[int],b: &mut [int])->int { b[0]=7\nreturn a[0] }\nfn main()->int {\nlet mut x:[int;4]=[0;4]\nreturn f(&x,&mut x)\n}";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        compile(source,TargetOs::LinuxX86_64,tier).unwrap_or_else(|e|panic!("{tier:?} {e:?}"));
    }
}
#[test]
fn pool_write_cannot_use_the_same_concrete_array_as_metadata_and_data(){
    let source="fn main()->int {\nlet a=std.mem.fixed_pool_allocator(1)\nlet mut s:[int;8]=[0;8]\nassert(std.mem.pool_init(a,&mut s,1)==0)\nlet ticket=std.mem.pool_alloc(a,&mut s,1)\nreturn std.mem.pool_write(a,&s,&mut s,ticket,0,12)\n}";
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let error=compile(source,target,tier).err().expect("overlapping pool accepted");
            assert!(error.title.contains("pool metadata and data slices overlap"),"{target:?} {tier:?} {error:?}");
        }
    }
}

#[test]
fn pool_slices_allow_adjacent_ranges_but_reject_known_partial_overlap(){
    for (data,accepted) in [("s.slice(5,10)",true),("s.slice(4,9)",false)] {
        let source=format!("fn main()->int {{\nlet a=std.mem.fixed_pool_allocator(1)\nlet mut x:[int;10]=[0;10]\nlet s=&mut x\nassert(std.mem.pool_init(a,s.slice(0,5),1)==0)\nlet ticket=std.mem.pool_alloc(a,s.slice(0,5),1)\nreturn std.mem.pool_write(a,s.slice(0,5),{data},ticket,0,12)\n}}");
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,TargetOs::LinuxX86_64,tier);
            if accepted {result.unwrap_or_else(|e|panic!("{tier:?} {e:?}"));}
            else {assert!(result.err().expect("overlap accepted").title.contains("pool metadata and data slices overlap"));}
        }
    }
}

#[test]
fn pool_overlap_through_sequenced_wrapper_is_detected_when_replay_resolves_it(){
    let source="fn wrapper(a:std.mem.Allocator,s:&[int],d:&mut [int],t:int)->int {\nreturn std.mem.pool_write(a,s,d,t,0,12)\n}\nfn main()->int {\nlet a=std.mem.fixed_pool_allocator(1)\nlet mut s:[int;8]=[0;8]\nassert(std.mem.pool_init(a,&mut s,1)==0)\nlet t=std.mem.pool_alloc(a,&mut s,1)\nreturn wrapper(a,&s,&mut s,t)\n}";
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let error=compile(source,target,tier).err().expect("wrapper overlap accepted");
            assert!(error.title.contains("pool metadata and data slices overlap"),"{target:?} {tier:?} {error:?}");
        }
    }
}

#[test]
fn unknown_subslice_on_same_local_pool_storage_is_not_assumed_disjoint(){
    let source="fn main()->int {\nlet a=std.mem.fixed_pool_allocator(1)\nlet mut x:[int;10]=[0;10]\nlet s=&mut x\nassert(std.mem.pool_init(a,s.slice(0,5),1)==0)\nlet t=std.mem.pool_alloc(a,s.slice(0,5),1)\nlet mut clock:[u8;16]=[u8(0);16]\nlet start=host_clock_read(1,&mut clock)-16\nreturn std.mem.pool_write(a,s.slice(0,5),s.slice(start,10),t,0,0)\n}";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        let error=compile(source,TargetOs::LinuxX86_64,tier).err().expect("unproved disjointness accepted");
        assert!(error.title.contains("pool metadata and data slices overlap or are not proven disjoint"),"{tier:?} {error:?}");
    }
}

#[test]
fn unresolved_partition_through_wrapper_is_not_assumed_disjoint(){
    let source="fn wrapper(a:std.mem.Allocator,s:&mut [int],t:int,start:int)->int {\nreturn std.mem.pool_write(a,s.slice(0,5),s.slice(start,10),t,0,0)\n}\nfn main()->int {\nlet a=std.mem.fixed_pool_allocator(1)\nlet mut s:[int;10]=[0;10]\nassert(std.mem.pool_init(a,(&mut s).slice(0,5),1)==0)\nlet t=std.mem.pool_alloc(a,(&mut s).slice(0,5),1)\nlet mut clock:[u8;16]=[u8(0);16]\nlet start=host_clock_read(1,&mut clock)-16\nreturn wrapper(a,&mut s,t,start)\n}";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        let e=compile(source,TargetOs::LinuxX86_64,tier).err().expect("unproved wrapped pool overlap accepted");
        assert!(e.title.contains("pool metadata and data slices overlap or are not proven disjoint"),"{tier:?} {e:?}");
    }
}

#[test]
fn replay_proves_adjacent_dynamic_partition_but_not_distinct_boundaries(){
    for (boundary,accept) in [("k",true),("other",false)] {
        let source=format!("fn wrapper(a:std.mem.Allocator,s:&mut [int],t:int,k:int,other:int)->int {{\nreturn std.mem.pool_write(a,s.slice(0,k),s.slice({boundary},len(s)),t,0,37)\n}}\nfn main()->int {{\nlet a=std.mem.fixed_pool_allocator(1)\nlet mut s:[int;10]=[0;10]\nassert(std.mem.pool_init(a,(&mut s).slice(0,5),1)==0)\nlet t=std.mem.pool_alloc(a,(&mut s).slice(0,5),1)\nlet mut clock:[u8;16]=[u8(0);16]\nlet k=host_clock_read(1,&mut clock)-11\nlet other=host_clock_read(1,&mut clock)-11\nreturn wrapper(a,&mut s,t,k,other)\n}}");
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let result=compile(&source,TargetOs::LinuxX86_64,tier);
            if accept {result.unwrap_or_else(|e|panic!("{tier:?} {e:?}"));}
            else {assert!(result.err().expect("distinct unknown split accepted").title.contains("pool metadata and data slices overlap or are not proven disjoint"));}
        }
    }
}

#[cfg(all(target_os="linux", target_arch="x86_64"))]
#[test]
fn call_mutating_subslice_invalidates_backing_array_facts_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let source=r#"
fn write_first(dst: &mut [u8]) -> int {
    dst[0]=u8(42)
    return 0
}
fn main()->int {
    let mut bytes:[u8;4]=[u8(1),u8(2),u8(3),u8(4)]
    assert(write_first((&mut bytes).slice(1,3))==0)
    if bytes[1]!=42 {return 1}
    if bytes[0]!=1 or bytes[2]!=3 or bytes[3]!=4 {return 2}
    return 0
}
"#;
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        let art=compile(source,TargetOs::LinuxX86_64,tier).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=std::env::temp_dir().join(format!("golda-subslice-call-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let status=crate::spawn::try_status_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(&exe);
        assert_eq!(status.code(),Some(0),"{tier:?}");
    }
}

#[test]
fn p8_resize_consumes_old_owner_and_invalidates_its_slice(){
    let old_owner=r#"
fn main()->int {
    let b=alloc_buf(4)
    let s:&[int]=slice_from_buf(b,4)
    assert(s.len()==4)
    let mut status:[int;1]=[0]
    let next=try_resize_buf(b,8,&mut status)
    free_buf(next)
    return buf_len(b)
}
"#;
    let old_slice=r#"
fn main()->int {
    let b=alloc_buf(4)
    let s:&[int]=slice_from_buf(b,4)
    let mut status:[int;1]=[0]
    let next=try_resize_buf(b,8,&mut status)
    free_buf(next)
    return slice_sum(s)
}
"#;
    p8_expect_reject("resize old owner",old_owner);
    p8_expect_e0901("resize old slice",old_slice);
}

#[test]
fn p8_valid_resize_can_be_resliced_at_all_tiers(){
    let source=r#"
fn main()->int {
    let b=alloc_buf(4)
    let mut status:[int;1]=[0]
    let next=try_resize_buf(b,8,&mut status)
    let s:&[int]=slice_from_buf(next,8)
    let total=slice_sum(s)
    free_buf(next)
    return total
}
"#;
    p8_expect_ok("valid resize re-slice",source);
}

#[test]
fn p8_free_invalidates_a_nested_subslice(){
    let source=r#"
fn main()->int {
    let b=alloc_buf(4)
    let s:&[int]=slice_from_buf(b,4)
    free_buf(b)
    let nested=s.slice(0,2)
    return slice_sum(nested)
}
"#;
    p8_expect_e0901("nested subslice after free",source);
}

#[test]
fn p8_region_free_rejects_old_pool_ticket_and_slice(){
    // The metadata prefix is five words for one fixed-pool block.  The data
    // array is distinct so this pin is about the retired ticket/slice, not the
    // existing pool metadata/data overlap rule.
    let source=r#"
fn main()->int {
    let a=std.mem.fixed_pool_allocator(1)
    let mut x:[int;6]=[0;6]
    let mut y:[int;8]=[0;8]
    assert(std.mem.region_init(a,&mut x,1)==0)
    let ticket=std.mem.pool_alloc(a,(&mut x).slice(0,5),1)
    assert(std.mem.region_free(a,&mut x,ticket)==0)
    return std.mem.pool_write(a,(&mut x).slice(0,5),&mut y,ticket,0,9)
}
"#;
    p8_expect_e0901("pool ticket after region free",source);
}

#[test]
fn p8_buffer_slice_cannot_escape_through_struct_or_helper(){
    let aggregate=r#"
struct P8SliceBox { data:&[int] }
fn p8_wrap(s:&[int])->P8SliceBox { return new P8SliceBox {data:s} }
fn main()->int {
    let b=alloc_buf(4)
    let s:&[int]=slice_from_buf(b,4)
    let boxed=p8_wrap(s)
    free_buf(b)
    return slice_sum(boxed.data)
}
"#;
    let returned=r#"
fn p8_identity(s:&[int])->&[int] { return s }
fn main()->int {
    let b=alloc_buf(4)
    let s:&[int]=slice_from_buf(b,4)
    let escaped=p8_identity(s)
    free_buf(b)
    return slice_sum(escaped)
}
"#;
    p8_expect_reject("slice in returned aggregate",aggregate);
    p8_expect_reject("slice returned from helper",returned);
}

#[test]
fn p8_cleanup_early_return_must_not_skip_free(){
    let bad=r#"
fn p8_cleanup_bad(b:OwnedBuf,early:bool)->int {
    if early { return 0 }
    free_buf(b)
    return 0
}
fn main()->int {
    let b=alloc_buf(4)
    return p8_cleanup_bad(b,true)
}
"#;
    let good=r#"
fn p8_cleanup_good(b:OwnedBuf,early:bool)->int {
    defer free_buf(b)
    if early { return 0 }
    return 0
}
fn main()->int {
    let b=alloc_buf(4)
    return p8_cleanup_good(b,true)
}
"#;
    p8_expect_reject("cleanup early return before free",bad);
    p8_expect_ok("cleanup exactly once on early return",good);
}

#[test]
fn p8_pool_write_rejects_two_mutable_parameter_aliases(){
    let source=r#"
fn p8_pool_alias(a:std.mem.Allocator,metadata:&mut [int],data:&mut [int],ticket:int)->int {
    return std.mem.pool_write(a,metadata,data,ticket,0,12)
}
fn main()->int {
    let a=std.mem.fixed_pool_allocator(1)
    let mut s:[int;8]=[0;8]
    assert(std.mem.pool_init(a,&mut s,1)==0)
    let ticket=std.mem.pool_alloc(a,&mut s,1)
    return p8_pool_alias(a,&mut s,&mut s,ticket)
}
"#;
    for tier in P8_TIERS{
        let error=compile(source,TargetOs::LinuxX86_64,tier).err().expect("two mutable pool aliases accepted");
        assert!(error.title.contains("pool metadata and data slices overlap"),"{tier:?}: {error:?}");
    }
}

#[path = "support/spawn.rs"]
mod spawn;
