#![forbid(unsafe_code)]
//! Temporary B0 harness. OS directory names and a separately written record
//! decoder are reference expectations, not successful Unsupported/Unsupported.
use golda::{ast::{OptTier,TargetOs,SirExpr,SirStmt},cpu::CpuFeatures,stdlib::StdFn};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)}
const LIB:&str=include_str!("../runtime/host/linux_directory.gld");

#[test]
fn directory_signatures_purity_and_unsupported_targets(){
    for(name,f)in[("host_mkdir",StdFn::HostMkdir),("host_remove",StdFn::HostRemove),("host_rename",StdFn::HostRename),("host_open_dir",StdFn::HostOpenDir),("host_read_dir",StdFn::HostReadDir)]{assert!(!f.is_pure());assert_eq!(f.requires_linux_host(),f==StdFn::HostRename);assert!(f.eval_comptime(&[]).is_none());assert_eq!(StdFn::resolve(Some("fs"),name),Some(f));assert!(StdFn::all_names().contains(&name));}
    for expr in ["host_mkdir(1,448)","host_remove(\"x\",true)","host_rename(\"x\",1)","host_open_dir(1)","host_read_dir(0,&bytes)","host_read_dir(0,&mut bytes,0)"]{
        assert!(compile(&format!("fn main()->int {{let mut bytes:[u8;24]=[u8(0);24]\nreturn {expr}}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");
    }
    for ty in ["i8","u1","u16","int","bool"]{let zero=if ty=="bool"{"false"}else{"0"};assert!(compile(&format!("fn main()->int {{let mut bytes:[{ty};24]=[{zero};24]\nreturn host_read_dir(0,&mut bytes)}}"),OptTier::O0,TargetOs::LinuxX86_64).is_err());}
    for expr in ["host_mkdir(\"x\",448)","host_remove(\"x\",1)","host_rename(\"x\",\"y\")","host_open_dir(\"x\")","host_read_dir(0,&mut bytes)"]{for tier in TIERS{for target in [TargetOs::WindowsX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{let src=format!("fn main()->int {{let mut bytes:[u8;24]=[u8(0);24]\nreturn {expr}}}");if target==TargetOs::WindowsX86_64 && !expr.starts_with("host_rename("){compile(&src,tier,target).unwrap();}else{assert_eq!(compile(&src,tier,target).err().unwrap().code,"E0902");}}}}
}

#[test]
fn directory_reads_do_not_certify_uninitialized_raw_sir(){
    let source="fn main()->int {let mut bytes:[u8;24]=[u8(0);24]\nreturn host_read_dir(0,&mut bytes)}";
    let mut p=golda::frontend::SinglePassCompiler::new(source,TargetOs::LinuxX86_64).compile_unoptimized().unwrap();golda::sir_verify::verify_program(&p).unwrap();p.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let{init:SirExpr::ArrayRepeat{..},..}));assert!(golda::sir_verify::verify_program(&p).is_err());
}

#[test]
fn directory_operations_remain_unsupported_in_offline_os_oracles(){
    for expr in ["host_mkdir(\"x\",448)","host_remove(\"x\",1)","host_rename(\"x\",\"y\")","host_open_dir(\"x\")","host_read_dir(0,&mut bytes)"]{
        let p=golda::compile_to_sir_with_tier(&format!("fn main()->int {{let mut bytes:[u8;24]=[u8(0);24]\nreturn {expr}}}"),OptTier::O0).unwrap();
        assert!(matches!(golda::reference_eval::evaluate(&p,"main",&[],&mut 1000),Err(golda::reference_eval::EvalError::Unsupported)));let vm=golda::oracle_vm::PreparedProgram::new(&p).unwrap();assert!(matches!(vm.execute("main",&[],&mut 1000,&mut golda::oracle_vm::Scratch::default()),Err(golda::reference_eval::EvalError::Unsupported)));assert!(matches!(golda::memory_oracle::execute(&p,&[],Default::default()),Err(golda::memory_oracle::OracleError::Unsupported(_))));
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use std::{path::{Path,PathBuf},process::{Command,Output},os::unix::{fs::symlink,fs::PermissionsExt,ffi::OsStringExt,ffi::OsStrExt},collections::BTreeSet,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("golda_directory_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],path:&Path){std::fs::write(path,bytes).unwrap();std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(cmd:&mut Command)->Output{
        let path = cmd.get_program().to_os_string();
        crate::spawn::try_output_command(cmd, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:Output){assert_eq!(r.status.code(),Some(0),"stdout={:?} stderr={:?}",r.stdout,r.stderr);}
    fn build(source:&str,path:&Path,tier:OptTier){let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();exe(&art.bytes,path);}

    #[test]
    fn mkdir_remove_rename_errno_and_symlink_policy_all_tiers(){
        let source=r#"fn main()->int {
let directory=host_arg_at(1)
let destination=host_arg_at(2)
let file=host_arg_at(3)
let replaced=host_arg_at(4)
assert(host_mkdir(directory,448)==0)
assert(host_mkdir(directory,448)==-17)
assert(host_remove(directory,0)==-21)
let fd=host_open(file,1)
assert(fd>=0)
assert(host_write_byte(fd,65)==0)
assert(host_close(fd)==0)
assert(host_open_dir(file)==-20)
assert(host_remove(directory,1)==-39)
assert(host_remove(file,2)==-22)
assert(host_rename(file,replaced)==0)
assert(host_rename(directory,destination)==0)
assert(host_remove(destination,1)==0)
assert(host_remove(destination,1)==-2)
assert(host_remove(host_arg_at(5),0)==0)
assert(host_mkdir(destination,4096)==-22)
return 0}"#;
        let tmp=Temp::new();for tier in TIERS{let parent=tmp.0.join(format!("ops_{tier:?}"));build(source,&parent,tier);let old=tmp.0.join("исходная папка");let dest=tmp.0.join("переименованная");let file=old.join("file");let replaced=tmp.0.join("replace");let target=tmp.0.join("target");let link=tmp.0.join("link");std::fs::write(&replaced,b"old longer contents").unwrap();std::fs::write(&target,b"keep target").unwrap();symlink(&target,&link).unwrap();ok(run(crate::spawn::executable_command(std::path::Path::new(&(&parent))).arg(&old).arg(&dest).arg(&file).arg(&replaced).arg(&link)));assert!(!old.exists()&&!dest.exists()&&!file.exists());assert!(!link.symlink_metadata().is_ok());assert_eq!(std::fs::read(&replaced).unwrap(),b"A");assert_eq!(std::fs::read(&target).unwrap(),b"keep target");}
    }

    #[test]
    fn directory_listing_matches_os_byte_names_across_multiple_batches(){
        let tmp=Temp::new();let dir=tmp.0.join("entries");std::fs::create_dir(&dir).unwrap();let mut expected=BTreeSet::from([b".".to_vec(),b"..".to_vec()]);
        for i in 0..500{let name=format!("entry {i:04} with spaces").into_bytes();std::fs::write(dir.join(std::ffi::OsString::from_vec(name.clone())),[]).unwrap();expected.insert(name);}
        for name in [b"line\nbreak".to_vec(),vec![255,254,65],"каталог".as_bytes().to_vec(),vec![b'z';255]]{std::fs::create_dir(dir.join(std::ffi::OsString::from_vec(name.clone()))).unwrap();expected.insert(name);}
        symlink("missing-target",dir.join("dangling-link")).unwrap();expected.insert(b"dangling-link".to_vec());
        let os_names:BTreeSet<_>=std::fs::read_dir(&dir).unwrap().map(|e|e.unwrap().file_name().as_bytes().to_vec()).chain([b".".to_vec(),b"..".to_vec()]).collect();assert_eq!(os_names,expected);
        let source=Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/host/directory_probe.gld");for tier in TIERS{let art=golda::compile_file_with_options(&source,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();let path=tmp.0.join(format!("list_{tier:?}"));exe(&art.bytes,&path);let r=run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(&dir));assert_eq!(r.stdout.last(),Some(&0));let names:Vec<_>=r.stdout[..r.stdout.len()-1].split(|b|*b==0).map(|s|s.to_vec()).collect();assert_eq!(names.len(),expected.len());assert_eq!(names.into_iter().collect::<BTreeSet<_>>(),expected);ok(r);assert_eq!(run(&mut crate::spawn::executable_command(std::path::Path::new(&(&path)))).status.code(),Some(64));assert_eq!(run(crate::spawn::executable_command(std::path::Path::new(&(&path))).arg(tmp.0.join("missing"))).status.code(),Some(1));}
    }

    #[test]
    fn readdir_invalidates_alias_constants_and_preserves_tail_eof_and_errors(){
        let source=r#"fn step(fd:int,data:&mut[u8])->int{return host_read_dir(fd,data)}
fn main()->int {
let fd=host_open_dir(host_arg_at(1))
assert(fd>=0)
let mut bytes:[u8;128]=[u8(90);128]
let data:&mut[u8]=&mut bytes
assert(bytes[16]==90)
let count=step(fd,data)
assert(count==48)
assert((bytes[16] & 7)==0)
assert(bytes[127]==90)
assert(step(fd,data)==0)
assert(host_read_dir(fd,data.slice(0,0))==-22)
assert(host_close(fd)==0)
assert(step(fd,data)==-9)
assert(host_read_dir(4294967296,data)==-9)
assert(bytes[127]==90)
let mut oversized:[u8;65537]=[u8(0);65537]
assert(host_read_dir(0,&mut oversized)==-22)
let regular=host_open(host_arg_at(2),0)
assert(regular>=0)
assert(host_read_dir(regular,data)==-20)
assert(host_close(regular)==0)
return 0}"#;
        let tmp=Temp::new();let dir=tmp.0.join("empty");std::fs::create_dir(&dir).unwrap();let file=tmp.0.join("file");std::fs::write(&file,[]).unwrap();for tier in TIERS{let art=compile(source,tier,TargetOs::LinuxX86_64).unwrap();for diagnostic in [false,true]{let path=tmp.0.join(format!("read_{tier:?}_{diagnostic}"));let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,diagnostic).unwrap();exe(&bytes,&path);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(&dir).arg(&file)));}}
    }

    #[test]
    fn rename_views_and_path_validation_preserve_live_registers(){
        let source=r#"fn move_file(source:str,destination:str,a:int,b:int,c:int,d:int,e:int,f:int,g:int,text:str)->int {
let before=len(source)+len(destination)
assert(host_rename(source.slice(1,len(source)-1),destination.slice(1,len(destination)-1))==0)
assert(len(source)+len(destination)==before)
assert(text=="preserved")
return a+b+c+d+e+f+g
}
fn main()->int {
assert(move_file(host_arg_at(1),host_arg_at(2),1,2,4,8,16,32,64,"preserved")==127)
let invalid="a\0b"
assert(host_open_dir(invalid)==-22)
assert(host_mkdir(invalid,448)==-22)
assert(host_remove(invalid,0)==-22)
assert(host_rename(invalid,host_arg_at(3))==-22)
assert(host_rename(host_arg_at(3),invalid)==-22)
assert(host_mkdir(host_arg_at(3),-1)==-22)
assert(host_remove(host_arg_at(3),-1)==-22)
let longpath=host_arg_at(4)
assert(host_open_dir(longpath)==-36)
assert(host_mkdir(longpath,448)==-36)
assert(host_remove(longpath,0)==-36)
assert(host_rename(longpath,host_arg_at(3))==-36)
assert(host_rename(host_arg_at(3),longpath)==-36)
return 0}"#;
        let tmp=Temp::new();for tier in TIERS{let src=tmp.0.join("source с пробелом");let dst=tmp.0.join("destination");let keep=tmp.0.join("keep");std::fs::write(&src,b"payload").unwrap();std::fs::write(&keep,b"not removed").unwrap();let path=tmp.0.join(format!("views_{tier:?}"));build(source,&path,tier);ok(run(crate::spawn::executable_command(std::path::Path::new(&(path))).arg(format!("X{}Y",src.display())).arg(format!("X{}Y",dst.display())).arg(&keep).arg("a".repeat(4096))));assert!(!src.exists());assert_eq!(std::fs::read(&dst).unwrap(),b"payload");assert_eq!(std::fs::read(&keep).unwrap(),b"not removed");}
    }

    #[test]
    fn golda_dirent_parser_matches_a_separate_bounded_rust_decoder(){
        // Reference uses slicing, u16 decoding and position, unlike the Golda
        // index/loop implementation. Expected numeric fields are embedded data.
        fn reference(bytes:&[u8],offset:i64,used:i64)->Option<(usize,usize,usize,u8)>{let at=usize::try_from(offset).ok()?;let end=usize::try_from(used).ok()?;let visible=bytes.get(..end)?.get(at..)?;let header=visible.get(..24)?;let count=usize::from(u16::from_le_bytes([header[16],header[17]]));if count<24||count%8!=0{return None;}let record=visible.get(..count)?;let names=&record[19..];let n=names.iter().position(|b|*b==0)?;if n==0||names[..n].contains(&b'/'){return None;}Some((at+count,at+19,at+19+n,record[18]))}
        let mut base=vec![0u8;48];base[16]=24;base[18]=170;base[19]=b'a';base[40]=24;base[42]=4;base[43]=b'b';let mut cases=Vec::new();
        for size in [0u16,1,16,23,24,25,32,40,48,56,256,65535]{let mut b=base.clone();b[16..18].copy_from_slice(&size.to_le_bytes());cases.push((b,0,48));}
        for(at,used)in[(-1,48),(0,-1),(0,49),(0,0),(0,23),(0,24),(1,48),(24,48),(24,47),(48,48),(49,48)]{cases.push((base.clone(),at,used));}
        for value in [0u8,b'/',255]{let mut b=base.clone();b[19]=value;cases.push((b,0,24));}
        let mut missing=base.clone();missing[19..24].fill(65);cases.push((missing,0,24));
        let tmp=Temp::new();for(n,(bytes,at,used))in cases.into_iter().enumerate(){let expected=reference(&bytes,at,used);let literal=bytes.iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");let check=match expected{None=>"assert(parsed.is_err())".to_string(),Some((next,start,end,kind))=>format!("assert(parsed.is_ok())\nlet entry=parsed.unwrap_or(HostDirRecord::{{next:0,name_start:0,name_end:0,kind:u8(0)}})\nassert(entry.next=={next})\nassert(entry.name_start=={start})\nassert(entry.name_end=={end})\nassert(entry.kind=={kind})")};let source=format!("{LIB}\nfn main()->int {{let bytes:[u8;48]=[{literal}]\nlet parsed=host_directory_record(&bytes,{at},{used})\n{check}\nreturn 0}}");for tier in TIERS{let path=tmp.0.join(format!("parse_{n}_{tier:?}"));build(&source,&path,tier);ok(run(&mut crate::spawn::executable_command(std::path::Path::new(&(path)))));}}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
