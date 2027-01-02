#![forbid(unsafe_code)]
//! Temporary B0 harness. Native fault expectations/resource accounting are
//! independent of the compiler's abstract allocation model. No GC/helpers in
//! generated programs; Python ptrace is test instrumentation only.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
const LIB:&str=include_str!("../runtime/host/try_owned_buffer.gld");
fn compile(src:&str,tier:OptTier)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None)}
const GOOD:&str="fn main()->int{let mut status:[int;1]=[99]\nlet b=empty_buf()\nlet next=try_resize_buf(b,black_box(3),&mut status)\nfree_buf(next)\nreturn status[0]}";

#[test]
fn transactional_allocation_signatures_effects_and_targets_are_sealed(){
    for(name,f)in[("empty_buf",StdFn::EmptyBuf),("try_resize_buf",StdFn::TryResizeBuf)]{assert_eq!(StdFn::resolve(Some("mem"),name),Some(f));assert!(StdFn::all_names().contains(&name));assert!(!f.is_pure());assert!(!f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());}
    for tier in TIERS{
        golda::compile_source_with_options(GOOD,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(golda::compile_source_with_options(GOOD,target,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}
        assert_eq!(compile(&GOOD.replace("fn main", "irq_safe fn main"),tier).err().unwrap().code,"E0509");
        assert_eq!(compile("pure fn f()->OwnedBuf{return empty_buf()}\nfn main()->int{return 0}",tier).err().unwrap().code,"E0301");
        assert_eq!(compile("pure fn f(b:OwnedBuf,s:&mut[int])->OwnedBuf{return try_resize_buf(b,3,s)}\nfn main()->int{return 0}",tier).err().unwrap().code,"E0301");
        for expr in ["empty_buf(1)","try_resize_buf()","try_resize_buf(b,1)","try_resize_buf(b,1,&mut status,0)","try_resize_buf(b,true,&mut status)","try_resize_buf(0,1,&mut status)","try_resize_buf(b,1,&status)"]{
            let src=format!("fn main()->int{{let mut status:[int;1]=[0]\nlet b=empty_buf()\nlet n={expr}\nfree_buf(n)\nreturn 0}}");assert!(compile(&src,tier).is_err(),"accepted {expr}");
        }
        for(ty,zero)in[("u8","u8(0)"),("u64","0"),("bool","false"),("f64","0.0")]{assert!(compile(&GOOD.replace("status:[int;1]=[99]",&format!("status:[{ty};1]=[{zero}]")),tier).is_err());}
    }
}

#[test]
fn transactional_moves_reject_stale_aliased_leaking_and_frozen_operands(){
    let bodies=[
        "let b=alloc_buf(3)\nlet n=try_resize_buf(b,8,&mut status)\nlet bad=buf_len(b)\nfree_buf(n)\nreturn bad",
        "let b=alloc_buf(3)\nlet view:&[int]=slice_from_buf(b,3)\nlet n=try_resize_buf(b,8,&mut status)\nlet bad=slice_sum(view)\nfree_buf(n)\nreturn bad",
        "let b=alloc_buf(3)\nlet n=try_resize_buf(b,8,&mut status)\nlet view:&[int]=slice_from_buf(n,3)\nfree_buf(n)\nreturn slice_sum(view)",
        "let b=alloc_buf(3)\nlet alias:&mut[int]=buf_slice(b,3)\nlet n=try_resize_buf(b,8,alias)\nfree_buf(n)\nreturn 0",
        "let b=empty_buf()\nlet n=try_resize_buf(b,3,&mut status)\nreturn 0",
        "let b=empty_buf()\nfree_buf(b)\nlet n=try_resize_buf(b,3,&mut status)\nfree_buf(n)\nreturn 0",
        "let b=empty_buf()\nlet frozen=&status[0]\nlet n=try_resize_buf(b,3,&mut status)\nassert(*frozen==0)\nfree_buf(n)\nreturn 0",
    ];
    for tier in TIERS{for body in bodies{let src=format!("fn main()->int{{let mut status:[int;1]=[0]\n{body}}}");assert!(compile(&src,tier).is_err(),"accepted invalid move: {src}");}}
}

#[test]
fn raw_sir_resize_cannot_forge_initialization_types_or_owner_reuse(){
    let base=golda::frontend::SinglePassCompiler::new(GOOD,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&base).unwrap();
    let mut uninit=base.clone();uninit.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let{init:SirExpr::ArrayLit{..}|SirExpr::ArrayRepeat{..},..}));assert_eq!(golda::sir_verify::verify_program(&uninit).err().unwrap().code,"E0901");
    for bad in 0..5{
        let mut p=base.clone();let mut changed=false;
        for s in &mut p.funcs[0].body{if let SirStmt::Let{init:SirExpr::StdCall{func:StdFn::TryResizeBuf,args},..}=s{
            match bad{0=>args.clear(),1=>args[0]=SirExpr::Int(0),2=>args[1]=SirExpr::Bool(true),3=>args[2]=SirExpr::Int(0),_=>args.push(SirExpr::Int(0))}changed=true;
        }}assert!(changed);assert_eq!(golda::sir_verify::verify_program(&p).err().unwrap().code,"E0901");
    }
    // Buf-lifecycle slice: reference/VM model the owned-buffer
    // heap exactly (empty -> resize(3) succeeds, status 0);
    // memory_oracle still names the intrinsics Unsupported.
    let p=golda::compile_to_sir_with_tier(GOOD,OptTier::O0).unwrap();assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 100000),Ok(golda::reference_eval::Value::Int(0))));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 100000,&mut golda::oracle_vm::Scratch::default()),Ok(golda::reference_eval::Value::Int(0))));assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
}

#[test]
fn resize_does_not_erase_raw_stored_self_loans_or_readonly_status_authority(){
    let source=GOOD.replace("let b=empty_buf()","let b=alloc_buf(3)");
    let mut p=golda::frontend::SinglePassCompiler::new(&source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&p).unwrap();
    let owner=p.funcs[0].locals.iter().position(|l|l.name=="b").unwrap();
    let before=p.funcs[0].body.iter().position(|s|matches!(s,SirStmt::Let{init:SirExpr::StdCall{func:StdFn::TryResizeBuf,..},..})).unwrap();
    let borrow=SirExpr::StdCall{func:StdFn::SliceFromBuf,args:vec![SirExpr::Var(owner),SirExpr::Int(3)]};
    let raw=SirExpr::StdCall{func:StdFn::FatPtrRawPtr,args:vec![borrow]};
    p.funcs[0].body.insert(before,SirStmt::Expr(SirExpr::StdCall{func:StdFn::BufWrite,args:vec![SirExpr::Var(owner),SirExpr::Int(0),raw]}));
    assert_eq!(golda::sir_verify::verify_program(&p).err().unwrap().code,"E0901");
    let source=GOOD.replace("let b=empty_buf()","let readonly:&[int]=&status\nlet b=empty_buf()");
    let mut p=golda::frontend::SinglePassCompiler::new(&source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&p).unwrap();
    let slot=p.funcs[0].locals.iter().position(|l|l.name=="readonly").unwrap();
    for s in &mut p.funcs[0].body{if let SirStmt::Let{init:SirExpr::StdCall{func:StdFn::TryResizeBuf,args},..}=s{args[2]=SirExpr::Var(slot);}}
    assert_eq!(golda::sir_verify::verify_program(&p).err().unwrap().code,"E0901");
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{fs,io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,path::{Path,PathBuf},process::{Command,Output,Stdio},sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_recoverable_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],p:&Path){fs::write(p,bytes).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{for i in 0..20{match cmd.output(){Ok(r)=>return r,Err(e)if e.raw_os_error()==Some(26)&&i<19=>std::thread::sleep(std::time::Duration::from_millis(2)),Err(e)=>panic!("{e}")}}unreachable!()}
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"stdout={} stderr={}",String::from_utf8_lossy(&r.stdout),String::from_utf8_lossy(&r.stderr));}
    fn modes(art:&golda::BuildArtifact)->[Vec<u8>;2]{[art.bytes.clone(),golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap()]}
    fn trace(tool:&Path,report:&Path,period:usize,unmaps:usize,limit:usize)->Command{let mut c=Command::new("python3");c.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/linux_syscall_fault.py")).arg(report).arg(period.to_string()).arg(unmaps.to_string()).arg(limit.to_string()).arg(tool);c}
    fn resources(pid:u32)->(u64,usize){let mapped=fs::read_to_string(format!("/proc/{pid}/maps")).unwrap().lines().map(|line|{let(a,b)=line.split_whitespace().next().unwrap().split_once('-').unwrap();u64::from_str_radix(b,16).unwrap()-u64::from_str_radix(a,16).unwrap()}).sum();(mapped,fs::read_dir(format!("/proc/{pid}/fd")).unwrap().count())}
    fn stats(report:&Path,key:&str,expected:usize){let s=fs::read_to_string(report).unwrap();assert!(s.contains(&format!("\"{key}\": {expected}")),"{s}");}
    // Both synchronization points block the Golda child itself, not just the
    // tracer. Compare the actual process maps/fds before and after each batch.
    fn measured(cmd:&mut Command)->Output{
        let mut child=cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();let mut output=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();output.read_line(&mut line).unwrap();let pid:u32=line.trim().strip_prefix("pid ").unwrap().parse().unwrap();line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");let before=resources(pid);child.stdin.as_mut().unwrap().write_all(b"A").unwrap();line.clear();output.read_line(&mut line).unwrap();assert_eq!(line,"done\n");let after=resources(pid);child.stdin.take().unwrap().write_all(b"B").unwrap();let r=child.wait_with_output().unwrap();ok(&r);assert_eq!(before,after,"mappings or fds leaked");r
    }

    #[test]
    fn successful_resize_matches_reference_prefix_zero_tail_and_live_registers(){
        let src=format!(r#"{LIB}
fn live(a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->int{{
let mut status:[int;3]=[71,99,72]
let status_view:&mut[int]=&mut status
let first=owned_try_alloc(black_box(4097),status_view.slice(1,2))
assert(status[0]==71 and status[1]==0 and status[2]==72)
for i in 0..4097{{buf_write(first,i,i*37-9001)}}
let grown=owned_try_resize(first,black_box(2097152),status_view.slice(1,2))
assert(status[1]==0 and buf_len(grown)==2097152)
for i in 0..4097{{assert(buf_read(grown,i,0)==i*37-9001)}}
for i in 4097..8193{{assert(buf_read(grown,i,-1)==0)}}
assert(buf_read(grown,2097151,-1)==0)
let small=owned_try_resize(grown,black_box(17),status_view.slice(1,2))
assert(status[1]==0 and status[0]==71 and status[2]==72)
for i in 0..17{{assert(buf_read(small,i,0)==i*37-9001)}}
free_buf(small)
assert(text=="live across recoverable mapping")
return a+b+c+d+e+f+g
}}
fn main()->int{{assert(live(1,2,4,8,16,32,64,"live across recoverable mapping")==127)
return 0}}
"#);
        let t=Temp::new();for tier in TIERS{let art=compile(&src,tier).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let p=t.0.join(format!("live{tier:?}_{j}"));exe(bytes,&p);ok(&crate::spawn::output_command(&mut crate::spawn::executable_command(std::path::Path::new(&(p))), std::path::Path::new(&(p))));}}
    }

    #[test]
    fn raw_zero_allocation_cannot_create_an_unfreeable_empty_mapping(){
        let mut p=golda::frontend::SinglePassCompiler::new("fn main()->int{let b=alloc_buf(3)\nfree_buf(b)\nreturn 0}",TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
        for stmt in &mut p.funcs[0].body{if let SirStmt::Let{init:SirExpr::StdCall{func:StdFn::AllocBuf,args},..}=stmt{args[0]=SirExpr::Int(0);}}
        golda::sir_verify::verify_program(&p).unwrap();
        let t=Temp::new();for diagnostic in [false,true]{let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&p,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();let path=t.0.join(format!("raw_zero_{diagnostic}"));exe(&bytes,&path);let report=t.0.join("zero.json");assert_eq!(run(&mut trace(&path,&report,0,0,0)).status.code(),Some(103));stats(&report,"mmap",0);}
    }

    #[test]
    fn actual_mmap_refusal_is_recoverable_and_empty_status_traps_before_mapping(){
        let t=Temp::new();let src=format!("{LIB}\nfn main()->int{{let mut status:[int;1]=[99]\nlet b=owned_try_alloc(black_box(33554432),&mut status)\nassert(status[0]==-12 and buf_len(b)==0)\nfree_buf(b)\nreturn 0}}");
        for tier in TIERS{let art=compile(&src,tier).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let p=t.0.join(format!("limit{tier:?}_{j}"));exe(bytes,&p);let report=t.0.join("limit.json");ok(&run(&mut trace(&p,&report,0,0,128*1024*1024)));stats(&report,"mmap_failed",1);stats(&report,"injected",0);}}
        for tier in TIERS{let art=compile(&GOOD.replace("&mut status)","(&mut status).slice(0,0))"),tier).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let p=t.0.join(format!("short{tier:?}_{j}"));exe(bytes,&p);let report=t.0.join("short.json");assert_eq!(run(&mut trace(&p,&report,0,0,0)).status.code(),Some(102));stats(&report,"mmap",0);}}
    }

    #[test]
    fn failed_grow_keeps_every_byte_and_repeated_attempts_release_mappings(){
        let src=format!(r#"{LIB}
fn main()->int{{
println("ready")
assert(host_read_byte(0)==65)
for round in 0..32{{
let mut status:[int;1]=[0]
let first=owned_try_alloc(black_box(4097),&mut status)
assert(status[0]==0)
for i in 0..4097{{buf_write(first,i,i*37-9001)}}
let failed=owned_try_resize(first,black_box(8193),&mut status)
assert(status[0]==-12 and buf_len(failed)==4097)
for i in 0..4097{{assert(buf_read(failed,i,0)==i*37-9001)}}
free_buf(failed)
}}
println("done")
assert(host_read_byte(0)==66)
return 0}}
"#);
        let t=Temp::new();for tier in TIERS{let art=compile(&src,tier).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let p=t.0.join(format!("fail{tier:?}_{j}"));exe(bytes,&p);let report=t.0.join("fail.json");measured(&mut trace(&p,&report,2,0,0));stats(&report,"mmap",64);stats(&report,"mmap_failed",32);stats(&report,"munmap",32);}}
    }

    #[test]
    fn refused_old_unmap_rolls_back_new_mapping_and_double_refusal_is_fail_stop(){
        let src=format!(r#"{LIB}
fn main()->int{{
println("ready")
assert(host_read_byte(0)==65)
let mut status:[int;1]=[0]
let first=owned_try_alloc(black_box(4097),&mut status)
buf_write(first,4096,97)
let failed=owned_try_resize(first,black_box(8193),&mut status)
assert(status[0]==-22 and buf_len(failed)==4097)
assert(buf_read(failed,4096,-1)==97)
free_buf(failed)
println("done")
assert(host_read_byte(0)==66)
return 0}}
"#);
        let t=Temp::new();for tier in TIERS{let art=compile(&src,tier).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let p=t.0.join(format!("rollback{tier:?}_{j}"));exe(bytes,&p);let report=t.0.join("rollback.json");measured(&mut trace(&p,&report,0,1,0));stats(&report,"mmap",2);stats(&report,"munmap",3);stats(&report,"munmap_failed",1);
            let r=trace(&p,&report,0,2,0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();let mut r=r;r.stdin.take().unwrap().write_all(b"A").unwrap();assert_eq!(r.wait_with_output().unwrap().status.code(),Some(103));stats(&report,"munmap_failed",2);
        }}
    }

    #[test]
    fn every_partial_project_allocation_rolls_back_before_io_and_publication(){
        let t=Temp::new();let wrapper=t.0.join("wrapper.gld");fs::write(&wrapper,format!(r#"import "{}/selfhost/driver/project_publication.gld"
fn main()->int{{
println("ready")
assert(host_read_byte(0)==65)
for round in 0..16{{
let plain=project_heap_attempt(host_arg_at(1),1,16,4096,8192,4096)
assert(plain==-12)
let published=project_publish_attempt(host_arg_at(1),host_arg_at(2),host_arg_at(3),16,4096,8192,4096)
assert(published.status==-12 and published.cleanup==0)
}}
println("done")
assert(host_read_byte(0)==66)
return 0}}
"#,env!("CARGO_MANIFEST_DIR"))).unwrap();let entry=t.0.join("entry.gld");fs::write(&entry,"fn main()->int{return 0}\n").unwrap();let stage=t.0.join("stage");let destination=t.0.join("out");
        for tier in TIERS{let art=golda::compile_file_with_options(&wrapper,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();for(j,bytes)in modes(&art).iter().enumerate(){let tool=t.0.join(format!("project{tier:?}_{j}"));exe(bytes,&tool);for nth in 1..=6{let report=t.0.join("project.json");let mut cmd=trace(&tool,&report,nth,0,0);cmd.arg(&entry).arg(&stage).arg(&destination);measured(&mut cmd);stats(&report,"mmap",32*nth);stats(&report,"mmap_failed",32);stats(&report,"munmap",32*(nth-1));assert!(!stage.exists()&&!destination.exists());assert_eq!(fs::read_to_string(&entry).unwrap(),"fn main()->int{return 0}\n");}}}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
