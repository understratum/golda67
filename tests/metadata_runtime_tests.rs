#![forbid(unsafe_code)]
//! Temporary B0 OS boundary harness; retire into Golda independent fixtures.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
const LIB:&str=include_str!("../runtime/host/linux_metadata.gld");
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}

#[test]
fn metadata_signature_effects_ctfe_and_targets(){
    let f=StdFn::HostLstat;assert_eq!(StdFn::resolve(Some("fs"),"host_lstat"),Some(f));assert!(StdFn::all_names().contains(&"host_lstat"));assert!(!f.is_pure());assert!(!f.requires_linux_host());assert!(f.eval_comptime(&[]).is_none());
    for expr in ["host_lstat()","host_lstat(\"x\")","host_lstat(1,&mut bytes)","host_lstat(\"x\",&bytes)","host_lstat(\"x\",&mut bytes,0)"]{assert!(compile(&format!("fn main()->int {{let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    for ty in ["i8","u1","u16","int","bool"]{let zero=if ty=="bool"{"false"}else{"0"};assert!(compile(&format!("fn main()->int {{let mut bytes:[{ty};144]=[{zero};144]\nreturn host_lstat(\"x\",&mut bytes)}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    for tier in TIERS {assert!(compile("fn main()->int {let raw=host_arg_at(1)\nlet data:&mut[u8]=fat_ptr_make(fat_ptr_raw_ptr(raw),len(raw))\nreturn host_lstat(\"x\",data)}",tier,TargetOs::LinuxX86_64).is_err());}
    let src="fn main()->int {let mut bytes:[u8;144]=[u8(0);144]\nreturn host_lstat(\"x\",&mut bytes)}";
    for tier in TIERS{compile(src,tier,TargetOs::WindowsX86_64).unwrap();for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(compile(src,tier,target).err().unwrap().code,"E0902");}}
    assert!(compile("const N=host_lstat(\"x\",0)\nfn main()->int{return N}",OptTier::O0,TargetOs::LinuxX86_64).is_err());
}

#[test]
fn metadata_raw_sir_does_not_certify_uninitialized_or_wrong_output(){
    let src="fn main()->int {let mut bytes:[u8;144]=[u8(0);144]\nreturn host_lstat(\"x\",&mut bytes)}";
    let base=golda::frontend::SinglePassCompiler::new(src,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&base).unwrap();
    let mut p=base.clone();p.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let{init:SirExpr::ArrayRepeat{..},..}));assert!(golda::sir_verify::verify_program(&p).is_err());
    let mut p=base.clone();p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall{func:StdFn::HostLstat,args:vec![SirExpr::Int(0),SirExpr::Int(0)]}))];assert!(golda::sir_verify::verify_program(&p).is_err());
    golda::verified::VerifiedProgram::new(&base).unwrap().for_target(TargetOs::WindowsX86_64).unwrap();
}

#[test]
fn metadata_offline_oracles_are_unsupported(){
    let p=golda::compile_to_sir_with_tier("fn main()->int {let mut bytes:[u8;144]=[u8(0);144]\nreturn host_lstat(\"x\",&mut bytes)}",OptTier::O0).unwrap();
    assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output},os::unix::{fs::{symlink,PermissionsExt,MetadataExt},ffi::OsStringExt},sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_metadata_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?}, stderr={:?}",r.stdout,r.stderr);}
    fn build(src:&str,path:&Path,tier:OptTier){exe(&compile(src,tier,TargetOs::LinuxX86_64).unwrap().bytes,path);}

    #[test]
    fn metadata_matches_independent_os_for_byte_paths_links_and_large_sparse_file(){
        let tmp=Temp::new();let file=tmp.0.join("файл с пробелом");std::fs::write(&file,b"a\0b\xff").unwrap();std::fs::set_permissions(&file,std::fs::Permissions::from_mode(0o751)).unwrap();let hard=tmp.0.join("hard");std::fs::hard_link(&file,&hard).unwrap();let link=tmp.0.join("link");symlink(&file,&link).unwrap();let dangling=tmp.0.join("dangling");symlink("missing target",&dangling).unwrap();let binary=tmp.0.join(std::ffi::OsString::from_vec(vec![255,b' ',b'\n']));std::fs::write(&binary,[]).unwrap();let sparse=tmp.0.join("sparse");std::fs::File::create(&sparse).unwrap().set_len(5*1024*1024*1024+17).unwrap();
        let source=format!("{LIB}\nfn main()->int {{let m=host_metadata(host_arg_at(1)).unwrap_or(HostMetadata::{{device_id:u64(0),inode:u64(0),links:u64(0),mode:u32(0),uid:u32(0),gid:u32(0),size:-1}})\nprint_int(i64(m.device_id))\nprint(\"|\")\nprint_int(i64(m.inode))\nprint(\"|\")\nprint_int(i64(m.links))\nprint(\"|\")\nprint_int(i64(m.mode))\nprint(\"|\")\nprint_int(i64(m.uid))\nprint(\"|\")\nprint_int(i64(m.gid))\nprint(\"|\")\nprint_int(m.size)\nreturn 0}}");
        for tier in TIERS{let path=tmp.0.join(format!("os_{tier:?}"));build(&source,&path,tier);for input in [&file,&hard,&link,&dangling,&binary,&sparse,&tmp.0]{let m=std::fs::symlink_metadata(input).unwrap();let expected=format!("{}|{}|{}|{}|{}|{}|{}",m.dev()as i64,m.ino()as i64,m.nlink()as i64,m.mode(),m.uid(),m.gid(),m.size()as i64);let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(input));assert_eq!(r.stdout,expected.as_bytes(),"{input:?} {tier:?}");ok(r);}}
    }

    #[test]
    fn output_bounds_errno_guards_and_padding_are_explicit(){
        let src=r#"fn fill(path:str,bytes:&mut[u8])->int {return host_lstat(path,bytes)}
fn main()->int {
let mut bytes:[u8;160]=[u8(65);160]
let data:&mut [u8]=&mut bytes
assert(bytes[28]==65)
assert(host_lstat(host_arg_at(1),data.slice(1,144))==-22)
assert(host_lstat(host_arg_at(1),data.slice(0,0))==-22)
assert(host_lstat("",data)==-2)
assert(host_lstat("bad\0path",data)==-22)
assert(host_lstat(host_arg_at(2),data)==-36)
assert(host_lstat(host_arg_at(3),data)==-2)
assert(host_lstat(host_arg_at(4),data)==-20)
assert(host_lstat(host_arg_at(5),data)==-40)
for i in 0..160 { assert(data[i]==65) }
assert(host_lstat(host_arg_at(1),data.slice(1,145))==144)
assert(data[0]==65)
assert(bytes[28]==0)
let mut other:[u8;144]=[u8(65);144]
assert(other[27]==65)
assert(fill(host_arg_at(1),&mut other)==144)
assert(other[27]==0)
for i in 145..160 { assert(data[i]==65) }
for i in 121..145 { assert(data[i]==0) }
return 0}"#;
        let tmp=Temp::new();let file=tmp.0.join("file");std::fs::write(&file,b"payload").unwrap();let cycle=tmp.0.join("cycle");symlink("cycle",&cycle).unwrap();
        for tier in TIERS{let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let path=tmp.0.join(format!("guards_{tier:?}_{diagnostic}"));exe(&golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap(),&path);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&file).arg("x".repeat(4096)).arg(tmp.0.join("missing")).arg(file.join("child")).arg(cycle.join("child"))));}}
    }

    #[test]
    fn final_symlink_trailing_slash_and_component_policy(){
        let tmp=Temp::new();let dir=tmp.0.join("dir");std::fs::create_dir(&dir).unwrap();let file=dir.join("file");std::fs::write(&file,b"hello").unwrap();let alias=tmp.0.join("alias");symlink("dir",&alias).unwrap();let dangling=tmp.0.join("dangling");symlink("missing",&dangling).unwrap();
        for tier in TIERS{let path=tmp.0.join(format!("probe_{tier:?}"));let art=golda::compile_file_with_options(&Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/metadata_probe.gld"),TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();exe(&art.bytes,&path);for input in [&alias, &alias.join("file"), &alias.join("")] {let m=std::fs::symlink_metadata(input).unwrap();let expected=format!("{}|{}|{}|{}",m.mode(),m.size(),(m.mode()>>12)&15,m.mode()&4095);let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(input));assert_eq!(r.stdout,expected.as_bytes());ok(r);}
            let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(dangling.join("")));assert_eq!(r.status.code(),Some(1));assert_eq!(r.stdout,b"error:-2");
            assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));
        }
    }

    #[test]
    fn metadata_result_survives_helper_return_register_pressure_and_path_subview(){
        let src=format!(r#"{LIB}
fn inspect(path:str,a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->Result[HostMetadata,int]{{
let saved=len(path)
let result=host_metadata(path.slice(1,len(path)-1))
assert(len(path)==saved)
assert(a+b+c+d+e+f+g==127)
assert(text=="preserved")
return result
}}
fn main()->int{{match inspect(host_arg_at(1),1,2,4,8,16,32,64,"preserved"){{
Ok(m)=>{{assert(m.size==7)
assert(host_metadata_kind(m.mode)==8)}},
Err(e)=>{{return 9}},
}}
return 0}}
"#);
        let tmp=Temp::new();let file=tmp.0.join("file");std::fs::write(&file,b"payload").unwrap();for tier in TIERS{let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let path=tmp.0.join(format!("abi_{tier:?}_{diagnostic}"));exe(&golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap(),&path);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(format!("X{}Y",file.display()))));}}
    }

    #[test]
    fn golda_decoder_matches_independent_little_endian_reference(){
        let tmp=Temp::new();let mut cases=vec![vec![0;144],vec![255;144],(0..144).map(|i|i as u8).collect()];for i in [0,7,8,15,16,23,24,27,28,31,32,35,48,55]{let mut b=vec![0;144];b[i]=128;cases.push(b);}
        let mut source=String::from(LIB);source.push_str("\n");
        for(index,b)in cases.iter().enumerate(){let values=b.iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");source.push_str(&format!("fn case{index}()->int {{\nlet bytes{index}:[u8;144]=[{values}]\nlet m{index}=host_metadata_decode(&bytes{index},144).unwrap_or(HostMetadata::{{device_id:u64(0),inode:u64(0),links:u64(0),mode:u32(0),uid:u32(0),gid:u32(0),size:0}})\n"));for(field,at)in [("device_id",0),("inode",8),("links",16),("size",48)]{let value=i64::from_le_bytes(b[at..at+8].try_into().unwrap());let bits=format!("0x{:016x}",value as u64);let expected=if field=="size"{bits}else{format!("u64({bits})")};source.push_str(&format!("assert(m{index}.{field}=={expected})\n"));}for(field,at)in [("mode",24),("uid",28),("gid",32)]{let value=u32::from_le_bytes(b[at..at+4].try_into().unwrap());source.push_str(&format!("assert(m{index}.{field}==u32({value}))\n"));}source.push_str("return 0}\n");}
        source.push_str("fn main()->int {\n");for index in 0..cases.len(){source.push_str(&format!("assert(case{index}()==0)\n"));}source.push_str("return 0}\n");for tier in TIERS{let path=tmp.0.join(format!("decode_{tier:?}"));build(&source,&path,tier);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
