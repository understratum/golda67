#![forbid(unsafe_code)]
//! Temporary B0 directory PE/CPU/native gate. No native Windows claim on Linux.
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
  let root=Path::new(env!("CARGO_MANIFEST_DIR"));let dir=root.join("tmp_bench/windows_directory/images");fs::create_dir_all(&dir).unwrap();
  let lib=include_str!("../runtime/host/windows_directory.gld");
  let mut cases:Vec<(&str,String,bool,i32)>=vec![
   ("listing",String::new(),true,0),
   ("bounds",source(r#"let mut data:[u8;1026]=[u8(71);1026]
assert(host_open_dir("")==-22 and host_open_dir("x\0y")==-22)
assert(host_open_dir("x/")==-22 and host_open_dir("x\\")==-22)
let bad:[u8;1]=[u8(255)]
assert(host_open_dir(bytes_as_str(&bad))==-84)
assert(host_read_dir(-1,&mut data)==-9 and host_read_dir(0,&mut data)==-9)
assert(host_read_dir(384,&mut data)==-9 and host_read_dir(4294967296,&mut data)==-9)
assert(host_close(384)==-9 and host_close(4294967296)==-9)
let f=host_open("ordinary.bin",0)
assert(f==3 and host_read_dir(f,&mut data)==-20)
assert(host_close(f)==0)
let fd=host_open_dir("bounds-dir")
assert(fd==256)
assert(host_read_dir(fd,(&mut data).slice(1,24))==-22)
assert(host_read_dir(fd,(&mut data).slice(1,25))==-34)
assert(host_read_dir(fd,(&mut data).slice(1,1025))>=25)
assert(data[0]==71 and data[1025]==71)
assert(host_close(fd)==0)
assert(host_read_dir(fd,&mut data)==-9 and host_close(fd)==-9)"#),true,0),
   ("open_policy",source(r#"assert(host_open_dir("ordinary.bin")==-20)
assert(host_open_dir("missing")==-2)
assert(host_open_dir("junction")==-95)
assert(host_open_dir("dangling")==-95)
let fd=host_open_dir("empty")
assert(fd==256 and host_close(fd)==0)"#),true,0),
   ("empty",format!("{lib}\nfn check_dot(data:&[u8],n:int)->int{{let r=windows_directory_record(data,n).unwrap_or(WindowsDirectoryRecord::{{name_start:0,name_end:0,attributes:u32(0)}})\nlet name=bytes_as_str(data.slice(r.name_start,r.name_end))\nassert(name==\".\" or name==\"..\")\nreturn 1}}\n{}",source(r#"let fd=host_open_dir("empty")
assert(fd==256)
let mut data:[u8;1024]=[u8(71);1024]
let mut done=false
let mut count=0
while not done {
 let n=host_read_dir(fd,&mut data)
 assert(n>=0)
 if n==0 {done=true} else {
  count=count+check_dot(&data,n)
 }
}
assert(count<=2)
let copy=data[0]
assert(host_read_dir(fd,&mut data)==0 and data[0]==copy)
assert(host_close(fd)==0)"#)),true,0),
   ("many",format!("{lib}\nfn print_entry(data:&[u8],n:int)->int{{let r=windows_directory_record(data,n).unwrap_or(WindowsDirectoryRecord::{{name_start:0,name_end:0,attributes:u32(0)}})\nlet name=bytes_as_str(data.slice(r.name_start,r.name_end))\nif name==\".\" or name==\"..\" {{return 0}}\nprint(bytes_as_str(data.slice(0,n)))\nreturn 1}}\n{}",source(r#"let fd=host_open_dir("many")
assert(fd==256)
let mut data:[u8;1026]=[u8(71);1026]
let mut done=false
let mut count=0
while not done {
 let n=host_read_dir(fd,(&mut data).slice(1,1025))
 assert(n>=0)
 if n==0 {done=true} else {
  count=count+print_entry((&data).slice(1,1025),n)
 }
 assert(data[0]==71 and data[1025]==71)
}
assert(count==900)
assert(host_read_dir(fd,(&mut data).slice(1,1025))==0)
assert(host_close(fd)==0)"#)),true,0),
   ("reuse",source(r#"for i in 0..160 {
let f=host_open("ordinary.bin",0)
let d=host_open_dir("empty")
assert(f==3 and d==256)
assert(host_close(d)==0 and host_close(f)==0)
}
let a=host_open_dir("empty")
let b=host_open_dir("empty")
assert(a==256 and b==257)
let mut data:[u8;1024]=[u8(71);1024]
assert(host_read_dir(a,&mut data)>=0)
assert(host_read_dir(b,&mut data)>=0)
assert(host_close(a)==0 and host_close(b)==0)"#),true,0),
   ("slots",source(r#"for i in 0..128 {assert(host_open_dir("empty")==256+i)}
assert(host_open_dir("empty")==-24)
for i in 0..128 {assert(host_close(256+i)==0)}
assert(host_close(256)==-9)
let fd=host_open_dir("empty")
assert(fd==256 and host_close(fd)==0)"#),true,0),
  ];
  for (case,error) in [("alloc_refused",-12),("path_long",-36),("path_convert_failed",-84),("path_convert_mismatch",-84),("open_denied",-13),("type_failed",-9),("non_disk",-95),("tag_failed",-95),("tag_inconsistent",-95)]{
   cases.push((case,source(&format!("assert(host_open_dir(\"empty\")=={error})")),false,0));
  }
  for (case,error) in [("query_failed",-13),("query_partial_failure",-5),("query_unsupported",-95),("bad_next_alignment",-5),("bad_next_overlap",-5),("bad_next_extent",-5),("bad_name_odd",-5),("bad_name_empty",-5),("bad_name_extent",-5),("bad_name_nul",-5),("bad_name_slash",-5),("bad_name_backslash",-5),("bad_name_surrogate",-84),("name_convert_failed",-84),("name_convert_mismatch",-5)]{
   cases.push((case,source(&format!(r#"let fd=host_open_dir("empty")
assert(fd==256)
let mut data:[u8;1024]=[u8(71);1024]
assert(host_read_dir(fd,&mut data)=={error})
assert(host_read_dir(fd,&mut data)=={error})
for i in 0..1024 {{assert(data[i]==71)}}
assert(host_close(fd)==0)"#)),false,0));
  }
  cases.push(("close_failed",source(r#"let fd=host_open_dir("empty")
assert(fd==256 and host_close(fd)==-5)
assert(host_close(fd)==-9)"#),false,0));
  cases.push(("free_fatal",source(r#"let fd=host_open_dir("empty")
assert(fd==256)
host_close(fd)"#),false,103));
  cases.push(("open_cleanup_fatal",source("host_open_dir(\"empty\")"),false,103));
  let mut out=Vec::new();
  for (tier_index,tier) in TIERS.into_iter().enumerate(){for (case,src,native,exit) in &cases{
   let art=if *case=="listing"{golda::compile_file_with_options(&root.join("selfhost/r1/windows/directory_probe.gld"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap()}
   else{golda::compile_source_with_options(src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{case}: {e:?}"))};
   for diagnostic in [false,true]{let bytes=if diagnostic{golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::WindowsX86_64,&CpuFeatures::baseline(),false,true).unwrap()}else{art.bytes.clone()};
    let name=format!("{case}-O{tier_index}-{}",if diagnostic{"diagnostic"}else{"normal"});let path=dir.join(format!("{name}.exe"));fs::write(&path,bytes).unwrap();out.push(Image{name,path,case:case.to_string(),native:*native,exit:*exit});
   }
  }}
  let records=out.iter().map(|r|format!(r#"{{"name":"{}","case":"{}","file":"{}.exe","native":{},"exit":{}}}"#,r.name,r.case,r.name,r.native,r.exit)).collect::<Vec<_>>().join(",\n");
  fs::write(dir.join("manifest.json"),format!(r#"{{"schema":"golda.windows-directory.images.v1","native_windows_host":{},"records":[{}]}}"#,cfg!(all(target_os="windows",target_arch="x86_64")),records)).unwrap();out
 })
}
#[test]
fn windows_directory_images_keep_pe_import_count_and_state_bounds(){
 for image in images(){
  let b=fs::read(&image.path).unwrap();
  let names=imports(&b);
  assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);
  for name in ["GetFileInformationByHandleEx","FindFirstFileW","FindNextFileW","WideCharToMultiByte","FindClose"]{
   assert!(names.iter().any(|(n,_)|n==name),"{name} missing in {}",image.name);
  }
 }
 assert_eq!(images().len(),272);assert_eq!(images().iter().filter(|i|i.native).count(),56);
}
#[test]
fn windows_directory_preserves_output_types_init_effect_and_target_guards(){
 for tier in TIERS{
  for body in ["let mut bytes:[u8;72]\nreturn host_read_dir(256,&mut bytes)","let bytes:[u8;72]=[u8(0);72]\nreturn host_read_dir(256,&bytes)","let mut bytes:[int;72]=[0;72]\nreturn host_read_dir(256,&mut bytes)"]{assert!(golda::compile_source_with_options(&source(body),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_err());}
  for expr in ["host_rename(\"a\",\"b\")","host_chmod(\"x\",448)"]{assert_eq!(golda::compile_source_with_options(&source(&format!("let bytes:[u8;1]=[u8(0)]\nreturn {expr}")),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}
  for expr in ["host_open_dir(\"x\")","host_read_dir(256,&mut bytes)"]{
   for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{assert_eq!(golda::compile_source_with_options(&source(&format!("let mut bytes:[u8;72]=[u8(0);72]\nreturn {expr}")),target,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}
   assert!(golda::compile_source_with_options(&format!("pure fn f()->int{{let mut bytes:[u8;72]=[u8(0);72]\nreturn {expr}}}\nfn main()->int{{return f()}}"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_err());
  }
 }
}
#[cfg(all(target_os="windows",target_arch="x86_64"))]
#[test]
fn native_windows_executes_directory_images_and_compares_independent_names(){
 use std::{collections::BTreeSet,os::windows::fs::MetadataExt};
 for image in images().iter().filter(|i|i.native){
  let dir=image.path.parent().unwrap().join(&image.name);if dir.exists(){fs::remove_dir_all(&dir).unwrap();}fs::create_dir_all(&dir).unwrap();
  fs::create_dir(dir.join("empty")).unwrap();fs::write(dir.join("ordinary.bin"),b"keep").unwrap();
  fs::create_dir(dir.join("bounds-dir")).unwrap();fs::write(dir.join("bounds-dir/one"),[]).unwrap();
  let mut expected=BTreeSet::new();
  if image.case=="listing" || image.case=="open_policy" {
   let target=dir.join("каталог 😀");fs::create_dir(&target).unwrap();
   for name in ["данные 😀.bin","plain.txt"]{fs::write(target.join(name),b"keep").unwrap();expected.insert(name.to_string());}
   fs::create_dir(target.join("empty")).unwrap();expected.insert("empty".into());
   let junction=if image.case=="listing"{target.join("junction")}else{dir.join("junction")};
   let result=std::process::Command::new("cmd").args(["/D","/C","mklink","/J"]).arg(junction.to_string_lossy().replace('/', "\\")).arg(dir.join("empty").to_string_lossy().replace('/', "\\")).output().unwrap();assert!(result.status.success(),"{:?}",result);
   expected.insert("junction".into());
   if image.case=="open_policy"{
    fs::create_dir(dir.join("gone")).unwrap();let result=std::process::Command::new("cmd").args(["/D","/C","mklink","/J"]).arg(dir.join("dangling").to_string_lossy().replace('/', "\\")).arg(dir.join("gone").to_string_lossy().replace('/', "\\")).output().unwrap();assert!(result.status.success(),"{:?}",result);fs::remove_dir(dir.join("gone")).unwrap();
   }
  }
  if image.case=="many"{fs::create_dir(dir.join("many")).unwrap();for i in 0..900{let name=format!("file-{i:04}-данные😀.bin");fs::write(dir.join("many").join(&name),[]).unwrap();expected.insert(name);}}
  let result=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&image.path))).current_dir(&dir), std::path::Path::new(&(&image.path))).unwrap();assert_eq!(result.status.code(),Some(0),"{} {:?}",image.name,result.stderr);assert!(result.stderr.is_empty(),"{}",image.name);
  if image.case=="listing"{let names=result.stdout.split(|&b|b==0).filter(|n|!n.is_empty()).map(|n|String::from_utf8(n.to_vec()).unwrap()).collect::<Vec<_>>();assert_eq!(names.len(),4);assert_eq!(names.into_iter().collect::<BTreeSet<_>>(),expected);}
  else if image.case=="many"{let b=&result.stdout;let mut at=0;let mut names=Vec::new();while at<b.len(){assert_eq!(&b[at..at+4],b"GWD1");let n=u32_at(b,at+4);assert!(n>=25 && at+n<=b.len());let length=u32_at(b,at+12);assert_eq!(n,24+length);assert_eq!(u32_at(b,at+16),1);assert_eq!(u32_at(b,at+20),1);let name=String::from_utf8(b[at+24..at+n].to_vec()).unwrap();assert_eq!(u32_at(b,at+8) as u32,fs::symlink_metadata(dir.join("many").join(&name)).unwrap().file_attributes());names.push(name);at+=n;}assert_eq!(names.len(),900);assert_eq!(names.into_iter().collect::<BTreeSet<_>>(),expected);}
  else{assert!(result.stdout.is_empty());}
  assert_eq!(fs::read(dir.join("ordinary.bin")).unwrap(),b"keep");
  println!("WINDOWS_DIRECTORY_NATIVE_PASS {}",image.name);
 }
}

#[path = "support/spawn.rs"]
mod spawn;
