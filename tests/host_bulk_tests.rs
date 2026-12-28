#![forbid(unsafe_code)]
//! R1 bulk byte boundary: mandatory validation plus independent native bytes.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt,Type},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}

#[test]
fn bulk_contracts_reject_wrong_encoding_mutability_and_arity(){
    for func in [StdFn::HostRead,StdFn::HostWrite]{assert!(!func.is_pure());assert!(!func.requires_linux_host());assert!(func.eval_comptime(&[]).is_none());}
    for name in ["host_read","host_write"]{assert_eq!(StdFn::resolve(Some("fs"),name),StdFn::resolve(None,name));assert!(StdFn::all_names().contains(&name));}
    for ty in ["i8","u1","u5","u16","int","bool","f32"]{
        let zero=if ty=="bool"{"false"}else if ty=="f32"{"0.0"}else{"0"};
        for op in ["host_read","host_write"]{
            let src=format!("fn main() -> int {{ let mut bytes: [{ty};4]=[{zero};4]\nreturn {op}(0,&mut bytes,0,4) }}");
            assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{src}");
        }
    }
    for expression in ["host_read(0,&bytes,0,4)","host_read(0,&mut bytes,0)","host_write(1,&bytes,true,4)","host_read(0,\"text\",0,4)"]{
        let src=format!("fn main() -> int {{ let mut bytes:[u8;4]=[u8(0);4]\nreturn {expression} }}");
        assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{src}");
    }
    for op in ["host_read","host_write"]{for tier in TIERS{for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{
        let src=format!("fn main() -> int {{ let mut bytes:[u8;4]=[u8(0);4]\nreturn {op}(0,&mut bytes,0,4) }}");
        assert_eq!(compile(&src,tier,target).err().unwrap().code,"E0902");
    }
        let src=format!("fn main() -> int {{ let mut bytes:[u8;4]=[u8(0);4]\nreturn {op}(0,&mut bytes,0,4) }}");
        compile(&src,tier,TargetOs::WindowsX86_64).unwrap();
    }}
}

#[test]
fn raw_bulk_read_is_not_a_definite_initialization_certificate(){
    let src="fn main() -> int { let mut bytes:[u8;16]=[u8(0);16]\nlet data: &mut [u8]=&mut bytes\nreturn host_read(0,data,0,16) }";
    let base=golda::frontend::SinglePassCompiler::new(src,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&base).unwrap();
    let mut uninit=base.clone();
    let body=&mut uninit.funcs.iter_mut().find(|f|f.name=="main").unwrap().body;
    let index=body.iter().position(|s|matches!(s,SirStmt::Let {init:SirExpr::ArrayRepeat {..},..})).unwrap();body.remove(index);
    assert!(golda::sir_verify::verify_program(&uninit).is_err(),"host read fabricated definite initialized tail");
    let src="fn io(data: &mut [u8]) -> int { return host_read(0,data,0,1) }\nfn main() -> int { let mut bytes:[u8;1]=[u8(0);1]\nreturn io(&mut bytes) }";
    let base=golda::frontend::SinglePassCompiler::new(src,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    for (element,mutable) in [(Type::Bool,true),(Type::BitInt {signed:true,bits:8},true),(Type::BitInt {signed:false,bits:8},false)]{
        let mut p=base.clone();let f=p.funcs.iter_mut().find(|f|f.name=="io").unwrap();
        let ty=Type::Slice {elem:Box::new(element),mutable};let slot=f.params[0].2;f.params[0].1=ty.clone();f.locals[slot].ty=ty;
        assert!(golda::sir_verify::verify_program(&p).is_err(),"malformed byte input accepted");
    }
}

#[test]
fn bulk_requires_all_view_bytes_not_qword_padding_or_a_written_sibling(){
    use golda::{ast::*,span::Span,sir_verify::verify_program};
    let i=SirExpr::Int;let v=SirExpr::Var;
    let call=|func,args|SirExpr::StdCall {func,args};
    let byte=Type::BitInt {signed:false,bits:8};
    let ty=Type::Array(Box::new(byte),3);
    for op in [StdFn::HostRead,StdFn::HostWrite]{for count in [1,2,3]{
        let parent=call(StdFn::SliceFromArray,vec![v(0),i(3)]);
        let view=call(StdFn::SliceSubslice {elem_size:1},vec![parent,i(1),i(1+count)]);
        let p=CompiledProgram {funcs:vec![SirFunc {name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,
            locals:vec![LocalSlot {name:"bytes".into(),ty:ty.clone(),qword_count:1}],span:Span::new(0,0),
            body:vec![SirStmt::IndexAssign {base_slot:0,idx:i(1),val:i(42)},
                SirStmt::Expr(call(op,vec![i(-1),view,i(0),i(count)])),SirStmt::Return(Some(i(0)))]}],
            strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()};
        let result=verify_program(&p);
        if count==1{result.unwrap();}else{let e=result.unwrap_err();assert!(e.title.contains("initialization"),"{e:?}");}
    }}
}

#[test]
fn bulk_syscalls_are_explicitly_unsupported_by_offline_oracles(){
    let p=golda::compile_to_sir_with_tier("fn main() -> int { let mut bytes:[u8;1]=[u8(0);1]\nreturn host_read(0,&mut bytes,0,1) }",OptTier::O0).unwrap();
    assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));
    let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();
    assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));
    assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{path::{Path,PathBuf},io::{Read,Write},process::{Command,Output,Stdio},os::{unix::{fs::PermissionsExt,net::UnixStream},fd::OwnedFd},sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {fn new()->Self{let p=std::env::temp_dir().join(format!("golda_bulk_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}
    impl Drop for Temp {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?} stderr={:?}",r.stdout,r.stderr);}

    #[test]
    fn bulk_copy_streams_multimegabyte_binary_and_empty_files_all_tiers(){
        let tmp=Temp::new();let input=tmp.0.join("вход большой с пробелом.bin");let output=tmp.0.join("копия.bin");
        let source=Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/bulk_copy_probe.gld");
        let payload:Vec<u8>=(0..2_097_155).map(|i|(i%256)as u8).collect();
        for tier in TIERS {
            let art=golda::compile_file_with_options(&source,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
            let path=tmp.0.join(format!("copy_{tier:?}"));exe(&art.bytes,&path);
            for bytes in [payload.as_slice(),&[0,255,1][..],&[][..]]{
                std::fs::write(&input,bytes).unwrap();std::fs::write(&output,b"old trailing bytes").unwrap();
                let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&input).arg(&output));assert_eq!(r.stdout,format!("{}\n",bytes.len()).as_bytes());ok(r);
                assert_eq!(std::fs::read(&output).unwrap(),bytes);
            }
            assert_eq!(run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(tmp.0.join("missing")).arg(&output)).status.code(),Some(1));
            assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));
        }
    }

    #[test]
    fn partial_reads_preserve_sentinels_and_never_reuse_pre_read_constants(){
        let src=r#"
fn read_chunk(fd: int, data: &mut [u8]) -> int { return host_read(fd,data,2,4) }
fn main() -> int {
    let mut bytes:[u8;16]=[u8(90);16]
    let view: &mut [u8]=&mut bytes
    let before=bytes[2]
    assert(before==90)
    assert(read_chunk(0,view)==3)
    assert(bytes[0]==90)
    assert(bytes[2]==0)
    assert(bytes[3]==255)
    assert(bytes[4]==65)
    assert(bytes[5]==90)
    assert(host_read(0,view,0,16)==0)
    assert(bytes[3]==255)
    assert(host_read(0,view,-1,1)==-22)
    assert(host_read(0,view,0,-1)==-22)
    assert(host_read(0,view,16,1)==-22)
    assert(host_read(0,view,9223372036854775807,1)==-22)
    assert(host_read(0,view,1,9223372036854775807)==-22)
    assert(host_read(4294967296,view,0,1)==-9)
    assert(host_read(0,view,16,0)==0)
    assert(bytes[3]==255)
    return 0
}
"#;
        let tmp=Temp::new();
        for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();
            for diagnostic in [false,true]{
                let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();
                let path=tmp.0.join(format!("short_{tier:?}_{diagnostic}"));exe(&bytes,&path);
                let (mut source,input)=UnixStream::pair().unwrap();source.write_all(&[0,255,65]).unwrap();source.shutdown(std::net::Shutdown::Write).unwrap();
                ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).stdin(Stdio::from(OwnedFd::from(input)))));
            }
        }
    }

    #[test]
    fn nonblocking_short_writes_keep_prefix_and_surface_eagain_without_spinning(){
        let root=Path::new(env!("CARGO_MANIFEST_DIR"));let wrappers=std::fs::read_to_string(root.join("runtime/host/linux_bulk_io.gld")).unwrap();
        let src=format!("{wrappers}\nfn main() -> int {{ let bytes:[u8;262144]=[u8(65);262144]\nlet result=host_write_all(1,&bytes,0,262144)\nassert(result.is_err())\nlet error=match result {{Ok(_) => 0, Err(e) => e}}\nassert(error==-11)\nreturn 0 }}");
        let tmp=Temp::new();
        for tier in TIERS {
            let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap();let path=tmp.0.join(format!("nonblocking_{tier:?}"));exe(&art.bytes,&path);
            let (mut sink,output)=UnixStream::pair().unwrap();output.set_nonblocking(true).unwrap();
            ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).stdout(Stdio::from(OwnedFd::from(output)))));
            let mut bytes=Vec::new();sink.read_to_end(&mut bytes).unwrap();
            assert!(!bytes.is_empty()&&bytes.len()<262144,"test requires a partial write before EAGAIN");assert!(bytes.iter().all(|b|*b==65));
        }
    }

    #[test]
    fn partial_ranges_write_only_selected_bytes_and_report_os_errors(){
        let src=r#"
fn io(data: &mut [u8],a: int,b: int,c: int,d: int,e: int,f: int,g: int) -> int {
    let full=host_open("/dev/full",1)
    assert(full>=0)
    assert(host_write(full,data,0,len(data))==-28)
    assert(host_close(full)==0)
    assert(host_write(1,data,0,-1)==-22)
    assert(host_write(1,data,7,2)==-22)
    assert(host_write(1,data,8,0)==0)
    assert(host_write(4294967297,data,0,1)==-9)
    assert(host_write(1,data,2,3)==3)
    return a+b+c+d+e+f+g
}
fn main() -> int {
    let mut bytes:[u8;8]=[u8(90);8]
    bytes[2]=u8(0)
    bytes[3]=u8(255)
    bytes[4]=u8(65)
    assert(io(&mut bytes,1,2,4,8,16,32,64)==127)
    return 0
}
"#;
        let tmp=Temp::new();for tier in TIERS{let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();let path=tmp.0.join(format!("ranges_{tier:?}"));exe(&art.bytes,&path);let r=run(&mut crate::spawn::executable_command(std::path::Path::new(&(path))));assert_eq!(r.stdout,[0,255,65]);ok(r);}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
