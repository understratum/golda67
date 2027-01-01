#![forbid(unsafe_code)]
//! B0 PE, fail-closed target/output guards and actual-Windows path/publication gate.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
use std::{fs,path::{Path,PathBuf},sync::OnceLock};
#[path="support/windows_pe.rs"] mod windows_pe;
use windows_pe::*;
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
struct Image{name:String,path:PathBuf,case:String,native:bool,exit:i32}
fn source(body:&str)->String{format!("fn main()->int{{{body}\nreturn 0}}")}
fn images()->&'static Vec<Image>{
 static IMAGES:OnceLock<Vec<Image>>=OnceLock::new();
 IMAGES.get_or_init(||{
  let root=Path::new(env!("CARGO_MANIFEST_DIR"));let dir=root.join("tmp_bench/windows_path/images");fs::create_dir_all(&dir).unwrap();
  let lib=include_str!("../runtime/host/windows_path.gld");
  let fallback="WindowsPathMetadata::{attributes:u32(0),volume_serial:u32(0),file_index:u64(0),size:-1,links:u32(0),created:u64(0),accessed:u64(0),written:u64(0),reparse_tag:u32(0)}";
  let mut cases:Vec<(&str,String,bool,i32)>=vec![
   ("success",String::new(),true,0),
   ("bounds",source(r#"let mut data:[u8;74]=[u8(71);74]
assert(host_lstat("x",(&mut data).slice(1,72))==-22)
assert(host_lstat("",&mut data)==-22)
assert(host_lstat("x/",&mut data)==-22)
assert(host_lstat("x\\",&mut data)==-22)
assert(host_lstat("x\0y",&mut data)==-22)
let bad:[u8;1]=[u8(255)]
assert(host_lstat(bytes_as_str(&bad),&mut data)==-84)
assert(host_rename_new("x\0y","dest")==-22)
assert(host_rename_new("source","x\0y")==-22)
assert(host_rename_new("source",bytes_as_str(&bad))==-84)
assert(host_remove("x\0y",0)==-22)
assert(host_mkdir("x\0y",0)==-22)
assert(host_mkdir("x",4294967296)==-22)
assert(host_mkdir("x",448)==0)
assert(host_mkdir("x",448)==-17)
assert(host_remove("x",1)==0)
assert(host_mkdir("x",511)==0)
assert(host_remove("x",1)==0)
assert(host_remove("x",4294967296)==-22)
for i in 0..74 {assert(data[i]==71)}"#),true,0),
   ("identity",format!("{lib}\n{}",source(&format!(r#"let a=windows_path_metadata("same.bin").unwrap_or({fallback})
let b=windows_path_metadata("alias.bin").unwrap_or({fallback})
let c=windows_path_metadata("other.bin").unwrap_or({fallback})
assert(windows_path_is_regular(a) and a.size==6 and a.links>=u32(2))
assert(windows_path_same_file(a,b) and not windows_path_same_file(a,c))
let mut raw:[u8;74]=[u8(71);74]
assert(host_lstat("same.bin",(&mut raw).slice(1,73))==72)
assert(raw[0]==71 and raw[73]==71)
print(bytes_as_str((&raw).slice(1,73)))"#))),true,0),
   ("junction",format!("{lib}\n{}",source(&format!(r#"let a=windows_path_metadata("link").unwrap_or({fallback})
let b=windows_path_metadata("target").unwrap_or({fallback})
assert(windows_path_is_reparse(a) and a.reparse_tag==u32(0xa0000003))
assert(not windows_path_is_directory(a) and not windows_path_is_regular(a))
assert(not windows_path_same_file(a,b))
assert(host_rename_new("link","moved")==0)
assert(windows_path_same_file(a,windows_path_metadata("moved").unwrap_or({fallback})))
assert(host_remove("moved",1)==0)
assert(windows_path_is_directory(windows_path_metadata("target").unwrap_or({fallback})))"#))),true,0),
   ("broken_junction",format!("{lib}\n{}",source(&format!(r#"let a=windows_path_metadata("link").unwrap_or({fallback})
assert(windows_path_is_reparse(a) and a.reparse_tag==u32(0xa0000003))
assert(host_remove("link",1)==0)"#))),true,0),
   ("lifecycle",source(r#"assert(host_mkdir("empty 😀 dir",0)==0)
assert(host_mkdir("empty 😀 dir",0)==-17)
assert(host_remove("empty 😀 dir",1)==0)
let fd=host_create_new("remove.bin")
assert(fd==3 and host_close(fd)==0)
assert(host_remove("remove.bin",0)==0)
assert(host_remove("missing",0)==-2)
assert(host_rename_new("missing","dest")==-2)"#),true,0),
   ("large_record",format!("{lib}\n{}",source(&format!(r#"let a=windows_path_metadata("record.bin").unwrap_or({fallback})
assert(a.size==5368709137 and a.file_index==u64(0xfedcba9801234567))
assert(a.volume_serial==u32(0x89abcdef) and a.created==u64(-1))
assert(windows_path_is_reparse(a) and not windows_path_is_regular(a))
assert(a.reparse_tag==u32(0x80000099))"#))),false,0),
  ];
  for (case,operation,error,exit) in [
   ("alloc_refused","host_rename_new(\"source\",\"dest\")",-12,0),
   ("second_query_failed","host_rename_new(\"source\",\"dest\")",-84,0),
   ("second_convert_failed","host_rename_new(\"source\",\"dest\")",-84,0),
   ("convert_mismatch","host_rename_new(\"source\",\"dest\")",-84,0),
   ("path_too_long","host_rename_new(\"source\",\"dest\")",-36,0),
   ("rename_denied","host_rename_new(\"source\",\"dest\")",-13,0),
   ("rename_conflict","host_rename_new(\"source\",\"dest\")",-17,0),
   ("self_rename","host_rename_new(\"source\",\"source\")",-17,0),
   ("case_self_rename","host_rename_new(\"source\",\"SOURCE\")",-17,0),
   ("cross_device","host_rename_new(\"source\",\"dest\")",-18,0),
   ("rename_unknown","host_rename_new(\"source\",\"dest\")",-5,0),
   ("mkdir_denied","host_mkdir(\"new\",0)",-13,0),
   ("remove_nonempty","host_remove(\"target\",1)",-39,0),
   ("open_failed","host_lstat(\"record.bin\",(&mut data).slice(1,73))",-2,0),
   ("gettype_failed","host_lstat(\"record.bin\",(&mut data).slice(1,73))",-9,0),
   ("non_disk","host_lstat(\"record.bin\",(&mut data).slice(1,73))",-95,0),
   ("info_partial_failure","host_lstat(\"record.bin\",(&mut data).slice(1,73))",-13,0),
   ("tag_partial_failure","host_lstat(\"record.bin\",(&mut data).slice(1,73))",-95,0),
   ("size_overflow","host_lstat(\"record.bin\",(&mut data).slice(1,73))",-75,0),
   ("free_fatal","host_lstat(\"record.bin\",(&mut data).slice(1,73))",72,103),
   ("close_fatal","host_lstat(\"record.bin\",(&mut data).slice(1,73))",72,103),
  ]{cases.push((case,source(&format!("let mut data:[u8;74]=[u8(71);74]\nassert({operation}=={error})\nfor i in 0..74 {{assert(data[i]==71)}}")),false,exit));}
  let mut out=Vec::new();
  for (tier_index,tier) in TIERS.into_iter().enumerate(){for (case,src,native,exit) in &cases{
   let art=if *case=="success"{golda::compile_file_with_options(&root.join("selfhost/r1/windows/path_probe.gld"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap()}
   else{golda::compile_source_with_options(src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{case}: {e:?}"))};
   for diagnostic in [false,true]{let bytes=if diagnostic{golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::WindowsX86_64,&CpuFeatures::baseline(),false,true).unwrap()}else{art.bytes.clone()};
    let name=format!("{case}-O{tier_index}-{}",if diagnostic{"diagnostic"}else{"normal"});let path=dir.join(format!("{name}.exe"));fs::write(&path,bytes).unwrap();out.push(Image{name,path,case:case.to_string(),native:*native,exit:*exit});
   }
  }}
  let records=out.iter().map(|r|format!(r#"{{"name":"{}","case":"{}","file":"{}.exe","native":{},"exit":{}}}"#,r.name,r.case,r.name,r.native,r.exit)).collect::<Vec<_>>().join(",\n");
  fs::write(dir.join("manifest.json"),format!(r#"{{"schema":"golda.windows-path.images.v1","native_windows_host":{},"records":[{}]}}"#,cfg!(all(target_os="windows",target_arch="x86_64")),records)).unwrap();out
 })
}
#[test]
fn windows_path_pe_imports_and_manifest(){
 for image in images(){let b=fs::read(&image.path).unwrap();let names=imports(&b);assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);for name in ["CreateDirectoryW","DeleteFileW","RemoveDirectoryW","MoveFileExW","GetFileInformationByHandleEx"]{assert!(names.iter().any(|(n,_)|n==name));}}
 assert_eq!(images().len(),208);assert_eq!(images().iter().filter(|i|i.native).count(),48);
}
#[test]
fn windows_path_preserves_output_and_target_seals(){
 for tier in TIERS{
  for body in ["let mut bytes:[u8;72]\nreturn host_lstat(\"x\",&mut bytes)","let bytes:[u8;72]=[u8(0);72]\nreturn host_lstat(\"x\",&bytes)","let mut bytes:[int;72]=[0;72]\nreturn host_lstat(\"x\",&mut bytes)"]{assert!(golda::compile_source_with_options(&source(body),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_err());}
  for expr in ["host_rename(\"a\",\"b\")","host_chmod(\"x\",448)"]{assert_eq!(golda::compile_source_with_options(&source(&format!("let mut bytes:[u8;144]=[u8(0);144]\nreturn {expr}")),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}
  for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{for expr in ["host_lstat(\"x\",&mut bytes)","host_mkdir(\"x\",0)","host_remove(\"x\",0)","host_rename_new(\"a\",\"b\")"]{assert_eq!(golda::compile_source_with_options(&source(&format!("let mut bytes:[u8;72]=[u8(0);72]\nreturn {expr}")),target,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}}
 }
}
#[cfg(all(target_os="windows",target_arch="x86_64"))]
#[test]
fn native_windows_executes_path_images_and_checks_namespace(){
 use std::os::windows::fs::MetadataExt;
 for image in images().iter().filter(|i|i.native){
  let dir=image.path.parent().unwrap().join(&image.name);if dir.exists(){fs::remove_dir_all(&dir).unwrap();}fs::create_dir_all(&dir).unwrap();
  if image.case=="identity"{fs::write(dir.join("same.bin"),[0,90,255,13,10,71]).unwrap();fs::hard_link(dir.join("same.bin"),dir.join("alias.bin")).unwrap();fs::write(dir.join("other.bin"),[0,90,255,13,10,71]).unwrap();}
  if image.case=="junction" || image.case=="broken_junction"{
   fs::create_dir(dir.join("target")).unwrap();fs::write(dir.join("target/keep.bin"),b"untouched").unwrap();
   let link=std::process::Command::new("cmd").args(["/D","/C","mklink","/J"]).arg(dir.join("link").to_string_lossy().replace('/', "\\")).arg(dir.join("target").to_string_lossy().replace('/', "\\")).output().unwrap();assert!(link.status.success(),"junction fixture: {:?}",link);
   if image.case=="broken_junction"{fs::remove_dir_all(dir.join("target")).unwrap();}
  }
  let result=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&image.path))).current_dir(&dir), std::path::Path::new(&(&image.path))).unwrap();assert_eq!(result.status.code(),Some(0),"{} {:?}",image.name,result.stderr);assert!(result.stderr.is_empty(),"{}",image.name);
  if image.case=="success"{assert_eq!(result.stdout,b"windows path probe ok\n");assert_eq!(fs::read(dir.join("публикация 😀 dir/готово.bin")).unwrap(),[0,90,255,13,10,71]);assert!(!dir.join("публикация 😀 dir/stage.bin").exists());assert!(!dir.join("no-posix-mode").exists());}
  else if image.case=="identity"{let b=&result.stdout;assert_eq!(b.len(),72);assert_eq!(&b[..8],&[71,87,80,49,72,0,0,0]);let m=fs::symlink_metadata(dir.join("same.bin")).unwrap();assert_eq!(u32_at(b,8) as u32,m.file_attributes());assert_eq!(u64_at(b,24),m.file_size());assert_eq!(u64_at(b,40),m.creation_time());assert_eq!(u64_at(b,56),m.last_write_time());assert!(u32_at(b,32)>=2);assert_eq!(u32_at(b,64),0);assert_eq!(u32_at(b,68),1);}
  else{assert!(result.stdout.is_empty());}
  if image.case=="junction"{assert_eq!(fs::read(dir.join("target/keep.bin")).unwrap(),b"untouched");assert!(fs::symlink_metadata(dir.join("link")).is_err() && fs::symlink_metadata(dir.join("moved")).is_err());}
  if image.case=="broken_junction"{assert!(fs::symlink_metadata(dir.join("link")).is_err());}
  if image.case=="lifecycle"{assert_eq!(fs::read_dir(&dir).unwrap().count(),0);}
  println!("WINDOWS_PATH_NATIVE_PASS {}",image.name);
 }
}

#[path = "support/spawn.rs"]
mod spawn;
