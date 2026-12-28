#![forbid(unsafe_code)]
//! B0 independent Windows descriptor record / random-access PE and native gate.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
use std::{fs,path::{Path,PathBuf},sync::OnceLock};
#[path="support/windows_pe.rs"] mod windows_pe;
use windows_pe::*;
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
struct Image{name:String,path:PathBuf,case:String,native:bool}
fn source(body:&str)->String{format!("fn main()->int{{{body}\nreturn 0}}")}
fn images()->&'static Vec<Image>{
 static IMAGES:OnceLock<Vec<Image>>=OnceLock::new();
 IMAGES.get_or_init(||{
  let root=Path::new(env!("CARGO_MANIFEST_DIR"));let dir=root.join("tmp_bench/windows_metadata/images");fs::create_dir_all(&dir).unwrap();
  let lib=include_str!("../runtime/host/windows_metadata.gld");
  let fallback="WindowsFileMetadata::{attributes:u32(0),volume_serial:u32(0),file_index:u64(0),size:-1,links:u32(0),created:u64(0),accessed:u64(0),written:u64(0)}";
  let mut cases:Vec<(&str,String,bool)>=vec![
   ("success",String::new(),true),
   ("bounds",source(r#"let mut data:[u8;66]=[u8(71);66]
for fd in 0..3 {assert(host_fstat(fd,&mut data)==-9)
assert(host_seek(fd,0,0)==-9)
assert(host_truncate(fd,0)==-9)}
assert(host_fstat(-1,&mut data)==-9 and host_seek(256,0,0)==-9)
assert(host_truncate(4294967296,0)==-9)
assert(host_fstat(3,&mut data)==-9)
let fd=host_open("bounds.bin",1)
assert(fd==3)
assert(host_fstat(fd,(&mut data).slice(0,63))==-22)
assert(host_seek(fd,-1,0)==-22 and host_seek(fd,0,-1)==-22)
assert(host_truncate(fd,-1)==-22)
assert(data[0]==71 and data[65]==71)
assert(host_close(fd)==0)"#),true),
   ("identity",format!("{lib}\n{}",source(&format!(r#"let first=host_open("same.bin",0)
let alias=host_open("alias.bin",0)
let other=host_open("other.bin",0)
let a=windows_descriptor_metadata(first).unwrap_or({fallback})
let b=windows_descriptor_metadata(alias).unwrap_or({fallback})
let c=windows_descriptor_metadata(other).unwrap_or({fallback})
assert(a.size==6 and a.links>=u32(2))
assert(windows_same_file(a,b) and not windows_same_file(a,c))
let mut raw:[u8;64]=[u8(0);64]
assert(host_fstat(first,&mut raw)==64)
print(bytes_as_str(&raw))
assert(host_close(first)==0 and host_close(alias)==0 and host_close(other)==0)"#))),true),
   ("large_record",format!("{lib}\n{}",source(&format!(r#"let fd=host_open("record.bin",0)
let m=windows_descriptor_metadata(fd).unwrap_or({fallback})
assert(m.size==5368709137 and m.volume_serial==u32(0x89abcdef))
assert(m.file_index==u64(0xfedcba9801234567) and m.created==u64(0xffffffffffffffff))
assert(host_close(fd)==0)"#))),false),
   ("non_disk",source(r#"let fd=host_open("record.bin",0)
let mut data:[u8;64]=[u8(71);64]
assert(host_fstat(fd,&mut data)==-95)
assert(host_seek(fd,0,0)==-29 and host_truncate(fd,0)==-29)
assert(data[0]==71 and data[63]==71)
assert(host_close(fd)==0)"#),false),
  ];
  for (case,operation,error) in [
   ("fstat_failed","host_fstat(fd,&mut data)",-9),
   ("fstat_partial_failure","host_fstat(fd,&mut data)",-13),
   ("fstat_overflow","host_fstat(fd,&mut data)",-75),
   ("seek_failed","host_seek(fd,1,0)",-22),
   ("seek_overflow","host_seek(fd,1,0)",-75),
   ("seek_negative_result","host_seek(fd,1,0)",-75),
   ("truncate_failed","host_truncate(fd,2)",-13),
   ("truncate_readonly","host_truncate(fd,2)",-30),
   ("gettype_failed","host_fstat(fd,&mut data)",-9),
  ]{cases.push((case,source(&format!("let fd=host_open(\"record.bin\",0)\nassert(fd==3)\nlet mut data:[u8;64]=[u8(71);64]\nassert({operation}=={error})\nassert(data[0]==71 and data[63]==71)\nassert(host_close(fd)==0)")),false));}
  let mut out=Vec::new();
  for (tier_index,tier) in TIERS.into_iter().enumerate(){for (case,src,native) in &cases{
   let art=if *case=="success"{golda::compile_file_with_options(&root.join("selfhost/r1/windows/metadata_probe.gld"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap()}
   else{golda::compile_source_with_options(src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{case}: {e:?}"))};
   for diagnostic in [false,true]{let bytes=if diagnostic{golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::WindowsX86_64,&CpuFeatures::baseline(),false,true).unwrap()}else{art.bytes.clone()};
    let name=format!("{case}-O{tier_index}-{}",if diagnostic{"diagnostic"}else{"normal"});let path=dir.join(format!("{name}.exe"));fs::write(&path,bytes).unwrap();out.push(Image{name,path,case:case.to_string(),native:*native});
   }
  }}
  let records=out.iter().map(|r|format!(r#"{{"name":"{}","case":"{}","file":"{}.exe","native":{},"exit":0}}"#,r.name,r.case,r.name,r.native)).collect::<Vec<_>>().join(",\n");
  fs::write(dir.join("manifest.json"),format!(r#"{{"schema":"golda.windows-metadata.images.v1","native_windows_host":{},"records":[{}]}}"#,cfg!(all(target_os="windows",target_arch="x86_64")),records)).unwrap();out
 })
}
#[test]
fn windows_metadata_pe_layout_and_target_capabilities(){
 for image in images(){let b=fs::read(&image.path).unwrap();let names=imports(&b);assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);for name in ["GetFileType","GetFileInformationByHandle","SetFilePointerEx","SetFileInformationByHandle"]{assert!(names.iter().any(|(n,_)|n==name));}}
 assert_eq!(images().len(),112);assert_eq!(images().iter().filter(|i|i.native).count(),24);
}
#[test]
fn windows_metadata_preserves_process_seal_and_output_guards(){
 for tier in TIERS{
  for body in ["let mut data:[u8;64]\nreturn host_fstat(3,&mut data)","let data:[u8;64]=[u8(0);64]\nreturn host_fstat(3,&data)","let mut data:[int;64]=[0;64]\nreturn host_fstat(3,&mut data)"]{assert!(golda::compile_source_with_options(&source(body),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_err());}
  for expr in ["host_fstat(3,&mut bytes)","host_seek(3,0,0)","host_truncate(3,0)"]{for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64]{golda::compile_source_with_options(&source(&format!("let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}")),target,CpuFeatures::baseline(),tier,None).unwrap();}for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(golda::compile_source_with_options(&source(&format!("let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}")),target,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}}
  for expr in ["host_chmod(\"x\",448)"]{assert_eq!(golda::compile_source_with_options(&source(&format!("let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}")),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}
 }
}
#[cfg(all(target_os="windows",target_arch="x86_64"))]
#[test]
fn native_windows_executes_metadata_images_and_checks_files(){
 use std::os::windows::fs::MetadataExt;
 for image in images().iter().filter(|i|i.native){
  let dir=image.path.parent().unwrap().join(&image.name);if dir.exists(){fs::remove_dir_all(&dir).unwrap();}fs::create_dir_all(&dir).unwrap();
  if image.case=="identity"{fs::write(dir.join("same.bin"),[0,90,255,13,10,71]).unwrap();fs::hard_link(dir.join("same.bin"),dir.join("alias.bin")).unwrap();fs::write(dir.join("other.bin"),[0,90,255,13,10,71]).unwrap();}
  let result=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&image.path))).current_dir(&dir), std::path::Path::new(&(&image.path))).unwrap();assert_eq!(result.status.code(),Some(0),"{} {:?}",image.name,result.stderr);assert!(result.stderr.is_empty(),"{}",image.name);
  if image.case=="success"{assert_eq!(result.stdout,b"windows metadata probe ok\n");assert_eq!(fs::read(dir.join("мета 😀 file.bin")).unwrap(),[0,90,255]);}
  else if image.case=="identity"{let b=&result.stdout;assert_eq!(b.len(),64);assert_eq!(&b[..8],&[71,87,77,49,64,0,0,0]);let m=fs::metadata(dir.join("same.bin")).unwrap();assert_eq!(u32_at(b,8) as u32,m.file_attributes());assert_eq!(u64_at(b,24),m.file_size());assert_eq!(u64_at(b,40),m.creation_time());assert_eq!(u64_at(b,56),m.last_write_time());assert!(u32_at(b,32)>=2);}
  else{assert!(result.stdout.is_empty());}
  println!("WINDOWS_METADATA_NATIVE_PASS {}",image.name);
 }
}

#[path = "support/spawn.rs"]
mod spawn;
