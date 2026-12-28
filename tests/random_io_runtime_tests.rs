#![forbid(unsafe_code)]
//! Temporary B0 independent OS/byte-model harness for random-access host I/O.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}
const META:&str=include_str!("../runtime/host/linux_metadata.gld");
// compile_source has no import resolver; file probe separately tests real imports.
fn lib()->String{format!("{META}\n{}",include_str!("../runtime/host/linux_random_io.gld").replacen("import \"linux_metadata.gld\"","",1))}

#[test]
fn random_io_contracts_purity_and_target_seals(){
    for(name,f)in[("host_seek",StdFn::HostSeek),("host_truncate",StdFn::HostTruncate),("host_fstat",StdFn::HostFstat)]{assert_eq!(StdFn::resolve(Some("fs"),name),Some(f));assert!(StdFn::all_names().contains(&name));assert!(!f.is_pure());assert!(!f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());}
    for expr in ["host_seek(0,0)","host_seek(0,0,true)","host_seek(\"x\",0,0)","host_truncate(0)","host_truncate(0,true)","host_fstat(0,&bytes)","host_fstat(0,&mut bytes,0)"]{assert!(compile(&format!("fn main()->int {{let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    for ty in ["i8","u1","u16","int","bool"]{let zero=if ty=="bool"{"false"}else{"0"};assert!(compile(&format!("fn main()->int {{let mut bytes:[{ty};144]=[{zero};144]\nreturn host_fstat(0,&mut bytes)}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    for expr in ["host_seek(0,0,0)","host_truncate(0,0)","host_fstat(0,&mut bytes)"]{for tier in TIERS{for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(compile(&format!("fn main()->int {{let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}}}"),tier,target).err().unwrap().code,"E0902");}}}
    for expr in ["host_seek(0,0,0)","host_truncate(0,0)"]{assert_eq!(compile(&format!("const N={expr}\nfn main()->int{{return N}}"),OptTier::O0,TargetOs::LinuxX86_64).err().unwrap().code,"E0402");}
}

#[test]
fn fstat_cannot_certify_uninitialized_storage_or_launder_readonly_bytes(){
    let src="fn main()->int {let mut bytes:[u8;144]=[u8(0);144]\nreturn host_fstat(0,&mut bytes)}";
    let base=golda::frontend::SinglePassCompiler::new(src,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&base).unwrap();
    let mut p=base.clone();p.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let{init:SirExpr::ArrayRepeat{..},..}));assert!(golda::sir_verify::verify_program(&p).is_err());
    for tier in TIERS{assert!(compile("fn main()->int {let raw=host_arg_at(1)\nlet data:&mut[u8]=fat_ptr_make(fat_ptr_raw_ptr(raw),len(raw))\nreturn host_fstat(0,data)}",tier,TargetOs::LinuxX86_64).is_err());}
    for func in [StdFn::HostSeek,StdFn::HostTruncate,StdFn::HostFstat]{let mut p=base.clone();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func,args:vec![]}))];assert!(golda::sir_verify::verify_program(&p).is_err());}
    golda::verified::VerifiedProgram::new(&base).unwrap().for_target(TargetOs::WindowsX86_64).unwrap();
}

#[test]
fn random_io_os_oracles_are_explicitly_unsupported(){
    for expr in ["host_seek(0,0,0)","host_truncate(0,0)","host_fstat(0,&mut bytes)"]{let p=golda::compile_to_sir_with_tier(&format!("fn main()->int {{let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}}}"),OptTier::O0).unwrap();assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));}
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output,Stdio},os::unix::{fs::PermissionsExt,ffi::OsStringExt},io::{Seek,SeekFrom},sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_random_io_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}
    fn build(src:&str,path:&Path,tier:OptTier){exe(&compile(src,tier,TargetOs::LinuxX86_64).unwrap().bytes,path);}

    #[test]
    fn signed_seek_sequences_match_independent_os_positions_and_errors(){
        let tmp=Temp::new();let file=tmp.0.join("file");std::fs::write(&file,vec![90;128]).unwrap();let mut reference=std::fs::File::open(&file).unwrap();
        let cases=[(0,0),(7,1),(-3,1),(-1,2),(10,2),(-1000,1),(i64::MIN,1),(0,1),(i64::MAX,0),(1,1),(0,1),(0,0)];let mut src=String::from("fn main()->int {let fd=host_open(host_arg_at(1),0)\nassert(fd>=0)\n");let mut expected=String::new();
        for(offset,whence)in cases{let request=match whence{0=>SeekFrom::Start(offset as u64),1=>SeekFrom::Current(offset),_=>SeekFrom::End(offset)};let result=reference.seek(request).map(|n|n as i64).unwrap_or_else(|e|-i64::from(e.raw_os_error().unwrap()));src.push_str(&format!("print_int(host_seek(fd,0x{:016x},{whence}))\nprint(\"|\")\n",offset as u64));expected.push_str(&format!("{result}|"));}
        src.push_str("assert(host_seek(fd,-1,0)==-22)\nassert(host_seek(fd,0,-1)==-22)\nassert(host_seek(fd,0,3)==-22)\nassert(host_seek(fd,0,4294967296)==-22)\nassert(host_close(fd)==0)\nreturn 0}");
        for tier in TIERS{let path=tmp.0.join(format!("seek_{tier:?}"));build(&src,&path,tier);let r=run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&file));assert_eq!(r.stdout,expected.as_bytes(),"{tier:?}");ok(r);}
    }

    #[test]
    fn truncate_sparse_growth_shrink_holes_and_position_are_observed_as_bytes(){
        let src=format!(r#"{}
fn main()->int{{
let path=host_arg_at(1)
let fd=host_open(path,1)
assert(fd>=0)
for i in 7..11 {{ assert(host_write_byte(fd,i)==0) }}
assert(host_truncate_checked(fd,5368709137).is_ok())
assert(host_seek_checked(fd,HostSeekFrom::Current(0)).unwrap_or(-1)==4)
assert(host_seek_checked(fd,HostSeekFrom::End(-1)).unwrap_or(-1)==5368709136)
assert(host_write_byte(fd,90)==0)
match host_descriptor_metadata(fd){{Ok(m)=>{{assert(m.size==5368709137)}},Err(e)=>{{return 2}},}}
let input=host_open(path,0)
assert(input>=0)
assert(host_seek(input,-2,2)==5368709135)
assert(host_read_byte(input)==0)
assert(host_read_byte(input)==90)
assert(host_read_byte(input)==256)
assert(host_close(input)==0)
assert(host_seek(fd,8,0)==8)
assert(host_truncate(fd,4)==0)
assert(host_seek(fd,0,1)==8)
assert(host_write_byte(fd,65)==0)
assert(host_seek(fd,0,2)==9)
assert(host_truncate(fd,12)==0)
assert(host_seek(fd,0,1)==9)
assert(host_truncate(fd,9)==0)
assert(host_close(fd)==0)
return 0}}
"#,lib());
        let tmp=Temp::new();for tier in TIERS{let path=tmp.0.join(format!("sparse_{tier:?}"));build(&src,&path,tier);let file=tmp.0.join(format!("данные {tier:?}"));ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&file)));assert_eq!(std::fs::read(file).unwrap(),[7,8,9,10,0,0,0,0,65]);}
    }

    #[test]
    fn errors_for_pipe_readonly_closed_wide_and_invalid_arguments(){
        let src=format!(r#"{}
fn main()->int{{
assert(host_seek(0,0,0)==-29)
assert(host_truncate(0,0)<0)
match host_descriptor_metadata(0){{Ok(m)=>{{assert(host_metadata_kind(m.mode)==1)}},Err(e)=>{{return 2}},}}
let fd=host_open(host_arg_at(1),0)
assert(fd>=0)
assert(host_truncate(fd,1)==-22)
assert(host_truncate(fd,-1)==-22)
let directory=host_open_dir(host_arg_at(2))
assert(directory>=0)
match host_descriptor_metadata(directory){{Ok(m)=>{{assert(host_metadata_kind(m.mode)==4)}},Err(e)=>{{return 3}},}}
assert(host_close(directory)==0)
assert(host_seek(fd,0,0)==0)
assert(host_close(fd)==0)
assert(host_seek(fd,0,0)==-9)
assert(host_truncate(fd,0)==-9)
for bad in 2147483648..2147483650 {{
assert(host_seek(bad,0,0)==-9)
assert(host_truncate(bad,0)==-9)
}}
assert(host_seek(4294967296,0,0)==-9)
assert(host_truncate(4294967296,0)==-9)
assert(host_seek(-1,0,3)==-9)
assert(host_truncate(-1,-1)==-9)
return 0}}
"#,lib());
        let tmp=Temp::new();let file=tmp.0.join("input");std::fs::write(&file,b"unchanged").unwrap();for tier in TIERS{let path=tmp.0.join(format!("errors_{tier:?}"));build(&src,&path,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).stdin(Stdio::piped()).arg(&file).arg(&tmp.0)));assert_eq!(std::fs::read(&file).unwrap(),b"unchanged");}
    }

    #[test]
    fn fd_metadata_keeps_open_identity_after_unlink_and_path_replacement(){
        let src=format!(r#"{}
fn main()->int{{
let path=host_arg_at(1)
let fd=host_open(path,0)
assert(fd>=0)
let original=host_descriptor_metadata(fd).unwrap_or(HostMetadata::{{device_id:u64(0),inode:u64(0),links:u64(0),mode:u32(0),uid:u32(0),gid:u32(0),size:0}})
assert(original.links==1)
assert(original.size==8)
assert(host_seek(fd,2,0)==2)
assert(host_remove(path,0)==0)
let next=host_open(path,1)
assert(next>=0)
assert(host_write_byte(next,65)==0)
assert(host_close(next)==0)
match host_descriptor_metadata(fd){{
Ok(m)=>{{assert(m.inode==original.inode)
assert(m.device_id==original.device_id)
assert(m.links==0)
assert(m.size==8)}},Err(e)=>{{return 2}},}}
match host_metadata(path){{Ok(m)=>{{assert(m.inode!=original.inode)
assert(m.size==1)}},Err(e)=>{{return 3}},}}
assert(host_seek(fd,0,1)==2)
assert(host_read_byte(fd)==100)
assert(host_close(fd)==0)
return 0}}
"#,lib());
        let tmp=Temp::new();for tier in TIERS{let file=tmp.0.join("file");std::fs::write(&file,b"old data").unwrap();let path=tmp.0.join(format!("identity_{tier:?}"));build(&src,&path,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&file)));assert_eq!(std::fs::read(&file).unwrap(),b"A");}
    }

    #[test]
    fn fstat_output_guards_padding_and_direct_helper_alias_invalidation(){
        let src=r#"fn fill(fd:int,data:&mut[u8])->int {return host_fstat(fd,data)}
fn main()->int {
let fd=host_open(host_arg_at(1),0)
assert(fd>=0)
let mut bytes:[u8;160]=[u8(65);160]
let data:&mut[u8]=&mut bytes
assert(bytes[28]==65)
assert(host_fstat(fd,data.slice(1,144))==-22)
assert(host_fstat(fd,data.slice(0,0))==-22)
assert(host_fstat(-1,data)==-9)
assert(host_fstat(4294967296,data)==-9)
for i in 0..160 { assert(data[i]==65) }
assert(host_fstat(fd,data.slice(1,145))==144)
assert(bytes[28]==0)
assert(bytes[0]==65)
for i in 145..160 { assert(data[i]==65) }
for i in 121..145 { assert(data[i]==0) }
let mut other:[u8;144]=[u8(90);144]
assert(other[27]==90)
assert(fill(fd,&mut other)==144)
assert(other[27]==0)
assert(host_close(fd)==0)
return 0}"#;
        let tmp=Temp::new();let file=tmp.0.join("input");std::fs::write(&file,b"payload").unwrap();for tier in TIERS{let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let path=tmp.0.join(format!("guard_{tier:?}_{diagnostic}"));exe(&golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap(),&path);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&file)));}}
    }

    #[test]
    fn typed_seek_enum_and_metadata_result_preserve_live_registers(){
        let src=format!(r#"{}
fn inspect(fd:int,a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->Result[HostMetadata,int]{{
assert(host_seek_checked(fd,HostSeekFrom::End(-1)).unwrap_or(-1)==6)
assert(host_seek_checked(fd,HostSeekFrom::Current(-2)).unwrap_or(-1)==4)
assert(host_seek_checked(fd,HostSeekFrom::Start(1)).unwrap_or(-1)==1)
let result=host_descriptor_metadata(fd)
assert(host_truncate(fd,0)==-22)
assert(a+b+c+d+e+f+g==127)
assert(text=="preserved")
return result
}}
fn main()->int{{let fd=host_open(host_arg_at(1),0)
assert(fd>=0)
match inspect(fd,1,2,4,8,16,32,64,"preserved"){{Ok(m)=>{{assert(m.size==7)
assert(host_metadata_kind(m.mode)==8)}},Err(e)=>{{return 2}},}}
assert(host_seek(fd,0,1)==1)
assert(host_read_byte(fd)==97)
assert(host_close(fd)==0)
return 0}}
"#,lib());
        let tmp=Temp::new();let file=tmp.0.join("input");std::fs::write(&file,b"payload").unwrap();for tier in TIERS{let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let path=tmp.0.join(format!("abi_{tier:?}_{diagnostic}"));exe(&golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap(),&path);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&file)));}}
    }

    #[test]
    fn multi_file_native_binary_header_patch_matches_independent_golden_bytes(){
        let tmp=Temp::new();for tier in TIERS{let path=tmp.0.join(format!("probe_{tier:?}"));let art=golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/random_file_probe.gld"),TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();exe(&art.bytes,&path);let file=tmp.0.join(std::ffi::OsString::from_vec(vec![255,b' ',b'\n']));let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&file));assert_eq!(r.stdout,b"16");ok(r);assert_eq!(std::fs::read(&file).unwrap(),b"GLD\0\x04\0\0\0\0\xff\nA\0\0\0\0");assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(tmp.0.join("missing/child")));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stdout,b"-2");}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
