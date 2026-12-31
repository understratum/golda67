#![forbid(unsafe_code)]
//! Temporary B0 harness; migrate to Golda. Native expectations do not depend on
//! the compiler's allocation model. No fixed address-reuse/throughput promise.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None)}
const RESIZE:&str=include_str!("../runtime/host/owned_buffer.gld");

#[test]
fn resize_does_not_resurrect_consumed_owners_or_borrows(){
    for body in [
        "let b=alloc_buf(3)\nlet next=owned_resize(b,8)\nlet bad=buf_len(b)\nfree_buf(next)\nreturn bad",
        "let b=alloc_buf(3)\nlet view: &[int]=slice_from_buf(b,3)\nlet next=owned_resize(b,8)\nlet bad=slice_sum(view)\nfree_buf(next)\nreturn bad",
        "let b=alloc_buf(3)\nfree_buf(b)\nlet next=alloc_buf(3)\nlet bad=buf_read(b,0,0)\nfree_buf(next)\nreturn bad",
        "let b=alloc_buf(3)\nlet next=owned_resize(b,0)\nfree_buf(next)\nreturn 0",
    ]{let src=format!("{RESIZE}\nfn main() -> int {{ {body} }}");for tier in TIERS{assert!(compile(&src,tier).is_err(),"stale/invalid owner accepted: {src}");}}
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output,Stdio},os::unix::fs::PermissionsExt,sync::atomic::{AtomicU64,Ordering},io::{Write,BufRead,BufReader}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_alloc_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}
    impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn executable(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(path:&Path)->Output{
        crate::spawn::try_output_command(crate::spawn::executable_command(path), path)
            .unwrap_or_else(|error| panic!("{error}"))
    }
    // Overlay-backed executables can transiently retain a writer after close.
    // Match run(): retry ETXTBSY only; never mask child failures or alter checks.
    fn spawn(cmd:&mut Command)->std::process::Child{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_spawn_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}

    #[test]
    fn repeated_alloc_free_is_zeroed_nonoverlapping_and_preserves_live_parameters(){
        let src=r#"
fn cycle(n: int[1..10000000],a: int,b: int,c: int,d: int,e: int,f: int,g: int,text: str) -> int {
    let live=alloc_buf(n)
    buf_write(live,n-1,97)
    for round in 0..32 {
        let next=alloc_buf(n)
        assert(buf_len(next)==n)
        assert(buf_read(next,0,-1)==0)
        assert(buf_read(next,n-1,-1)==0)
        buf_write(next,0,round+1)
        buf_write(next,n-1,round+9)
        assert(buf_read(live,n-1,-1)==97)
        free_buf(next)
    }
    assert(buf_read(live,n-1,-1)==97)
    free_buf(live)
    assert(text=="live across mapping")
    return a+b+c+d+e+f+g
}
fn main() -> int {
    assert(cycle(black_box(600000),1,2,4,8,16,32,64,"live across mapping")==127)
    return 0
}
"#;
        let tmp=Temp::new();for tier in TIERS{let art=compile(src,tier).unwrap();for diagnostic in [false,true]{
            let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();
            let path=tmp.0.join(format!("reuse_{tier:?}_{diagnostic}"));executable(&bytes,&path);ok(run(&path));
        }}
    }

    #[test]
    fn try_resize_preserves_slice_written_data_across_reborrow(){
        let src=r#"
fn main() -> int {
    let mut status:[int;1]=[0]
    let first=alloc_buf(black_box(4))
    let view:&mut[int]=buf_slice(first,4)
    view[0]=11
    view[1]=22
    view[2]=33
    view[3]=44
    assert(slice_sum(view)==110)
    let grown=try_resize_buf(first,black_box(8192),&mut status)
    assert(status[0]==0)
    let saved:&[int]=slice_from_buf(grown,4)
    assert(slice_sum(saved)==110)
    assert(buf_read(grown,4,-1)==0)
    free_buf(grown)
    return 0
}
"#;
        let tmp=Temp::new();for tier in TIERS{let art=compile(src,tier).unwrap();let path=tmp.0.join(format!("slice_resize_{tier:?}"));executable(&art.bytes,&path);ok(run(&path));}
    }

    #[test]
    fn resize_copies_an_independent_reference_sequence_and_zeroes_the_tail(){
        let src=format!(r#"{RESIZE}
fn main() -> int {{
    let first=alloc_buf(black_box(4097))
    for i in 0..4097 {{ buf_write(first,i,i*37-9001) }}
    let grown=owned_resize(first,black_box(2097152))
    for i in 0..4097 {{ assert(buf_read(grown,i,0)==i*37-9001) }}
    for i in 4097..8193 {{ assert(buf_read(grown,i,-1)==0) }}
    assert(buf_read(grown,2097151,-1)==0)
    let small=owned_resize(grown,black_box(17))
    for i in 0..17 {{ assert(buf_read(small,i,0)==i*37-9001) }}
    free_buf(small)
    return 0
}}
"#);
        let tmp=Temp::new();for tier in TIERS{let art=compile(&src,tier).unwrap();let path=tmp.0.join(format!("resize_{tier:?}"));executable(&art.bytes,&path);ok(run(&path));}
    }

    #[test]
    fn failed_try_resize_returns_the_unchanged_old_owner(){
        let src=r#"
fn main() -> int {
    let mut status:[int;1]=[0]
    let first=alloc_buf(black_box(4))
    buf_write(first,0,11)
    buf_write(first,1,22)
    buf_write(first,2,33)
    buf_write(first,3,44)
    let failed=try_resize_buf(first,black_box(576460752303423488),&mut status)
    assert(status[0]==-12)
    assert(buf_len(failed)==4)
    let saved:&[int]=slice_from_buf(failed,4)
    assert(slice_sum(saved)==110)
    let retry=try_resize_buf(failed,black_box(8),&mut status)
    assert(status[0]==0)
    assert(buf_read(retry,3,-1)==44)
    assert(buf_read(retry,4,-1)==0)
    free_buf(retry)
    return 0
}
"#;
        let tmp=Temp::new();for tier in TIERS{let art=compile(src,tier).unwrap();let path=tmp.0.join(format!("failed_resize_{tier:?}"));executable(&art.bytes,&path);ok(run(&path));}
    }

    #[test]
    fn region_resize_retires_old_ticket_and_fresh_allocation_is_valid(){
        let src=r#"
fn main() -> int {
    let a=std.mem.buddy_pool_allocator()
    let mut storage:[int;40]=[0;40]
    assert(std.mem.region_init(a,&mut storage,8)==0)
    let left=std.mem.region_alloc(a,&mut storage,2)
    let old=std.mem.region_alloc(a,&mut storage,2)
    assert(left>=0 and old>=0 and left!=old)
    assert(std.mem.region_write(a,&mut storage,old,0,42)==0)
    assert(std.mem.region_write(a,&mut storage,old,1,43)==0)
    assert(std.mem.region_free(a,&mut storage,left)==0)
    let grown=std.mem.region_resize(a,&mut storage,old,4)
    assert(grown>=0 and grown!=old)
    assert(std.mem.region_size(a,&storage,old)==-1)
    assert(std.mem.region_read_or(a,&storage,old,0,-1)==-1)
    assert(std.mem.region_read_or(a,&storage,grown,0,-1)==42)
    assert(std.mem.region_read_or(a,&storage,grown,1,-1)==43)
    assert(std.mem.region_free(a,&mut storage,grown)==0)
    let fresh=std.mem.region_alloc(a,&mut storage,2)
    assert(fresh>=0 and fresh!=old)
    assert(std.mem.region_size(a,&storage,old)==-1)
    assert(std.mem.region_write(a,&mut storage,fresh,0,99)==0)
    assert(std.mem.region_read_or(a,&storage,fresh,0,-1)==99)
    assert(std.mem.region_free(a,&mut storage,fresh)==0)
    return 0
}
"#;
        let tmp=Temp::new();for tier in TIERS{let art=compile(src,tier).unwrap();let path=tmp.0.join(format!("region_resize_{tier:?}"));executable(&art.bytes,&path);ok(run(&path));}
    }

    #[test]
    fn os_exhaustion_is_a_checked_trap_before_publishing_a_header(){
        // Arithmetic fits, but 4 EiB is beyond the supported x86-64 Linux user
        // address space, including five-level paging. No huge RAM is touched.
        let src="fn main() -> int { let b=alloc_buf(black_box(576460752303423488))\nfree_buf(b)\nreturn 0 }";
        let tmp=Temp::new();for tier in TIERS{let art=compile(src,tier).unwrap();let path=tmp.0.join(format!("exhaust_{tier:?}"));executable(&art.bytes,&path);assert_eq!(run(&path).status.code(),Some(103));}
    }

    #[test]
    fn free_returns_the_mapping_to_linux_not_just_a_zero_length_header(){
        let src=r#"
fn main() -> int {
    let b=alloc_buf(black_box(8388608))
    buf_write(b,8388607,51)
    println("mapped")
    assert(host_read_byte(0)==65)
    assert(buf_read(b,8388607,0)==51)
    free_buf(b)
    println("unmapped")
    assert(host_read_byte(0)==66)
    return 0
}
"#;
        fn mapped(pid:u32)->u64{std::fs::read_to_string(format!("/proc/{pid}/maps")).unwrap().lines().map(|line|{let range=line.split_whitespace().next().unwrap();let(a,b)=range.split_once('-').unwrap();u64::from_str_radix(b,16).unwrap()-u64::from_str_radix(a,16).unwrap()}).sum()}
        let tmp=Temp::new();for tier in TIERS{
            let art=compile(src,tier).unwrap();let path=tmp.0.join(format!("unmap_{tier:?}"));executable(&art.bytes,&path);
            let mut child=spawn(crate::spawn::executable_command(std::path::Path::new(&(path))).stdin(Stdio::piped()).stdout(Stdio::piped()));
            let mut output=BufReader::new(child.stdout.take().unwrap());let mut input=child.stdin.take().unwrap();let mut line=String::new();
            output.read_line(&mut line).unwrap();assert_eq!(line,"mapped\n");let before=mapped(child.id());input.write_all(b"A").unwrap();
            line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"unmapped\n");let after=mapped(child.id());
            // Include the header and Linux page rounding: 64 MiB payload + page.
            let reclaimed=before.checked_sub(after).unwrap();input.write_all(b"B").unwrap();assert_eq!(child.wait().unwrap().code(),Some(0));
            assert_eq!(reclaimed,64*1024*1024+4096,"mapping was not returned to OS");
        }
    }

    #[test]
    fn repeated_alloc_free_realloc_reuse_does_not_leak_mappings(){
        let src=String::from(RESIZE)+r#"
fn main() -> int {
    println("ready")
    assert(host_read_byte(0)==65)
    for round in 0..32 {
        let first=alloc_buf(black_box(8192))
        let second=alloc_buf(black_box(8192))
        buf_write(first,0,round+1)
        buf_write(second,8191,round+2)
        let grown=owned_resize(first,black_box(16384))
        assert(buf_read(grown,0,-1)==round+1)
        assert(buf_read(grown,8191,-1)==round+2)
        free_buf(grown)
        free_buf(second)
        let reused=alloc_buf(black_box(8192))
        assert(buf_read(reused,0,-1)==0)
        free_buf(reused)
    }
    println("done")
    assert(host_read_byte(0)==66)
    return 0
}
"#;
        fn mapped(pid:u32)->u64{std::fs::read_to_string(format!("/proc/{pid}/maps")).unwrap().lines().map(|line|{let range=line.split_whitespace().next().unwrap();let(a,b)=range.split_once('-').unwrap();u64::from_str_radix(b,16).unwrap()-u64::from_str_radix(a,16).unwrap()}).sum()}
        let tmp=Temp::new();for tier in TIERS{
            let art=compile(&src,tier).unwrap();let path=tmp.0.join(format!("reuse_leak_{tier:?}"));executable(&art.bytes,&path);
            let mut child=spawn(crate::spawn::executable_command(std::path::Path::new(&(path))).stdin(Stdio::piped()).stdout(Stdio::piped()));
            let mut output=BufReader::new(child.stdout.take().unwrap());let mut input=child.stdin.take().unwrap();let mut line=String::new();
            output.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");let before=mapped(child.id());input.write_all(b"A").unwrap();
            line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"done\n");let after=mapped(child.id());
            assert_eq!(before,after,"alloc/free/realloc mapping bytes changed");
            input.write_all(b"B").unwrap();assert_eq!(child.wait().unwrap().code(),Some(0));
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
