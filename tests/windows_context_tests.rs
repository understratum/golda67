#![forbid(unsafe_code)]
//! Temporary B0 PE / actual-Windows gate. Shims never count as native evidence.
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
  let root=Path::new(env!("CARGO_MANIFEST_DIR"));let dir=root.join("tmp_bench/windows_context/images");fs::create_dir_all(&dir).unwrap();
  let mut cases:Vec<(&str,String,bool,i32)>=vec![
   ("success",String::new(),true,0),
   ("enumerate",source(r#"assert(host_arg_count()==6)
for i in 1..host_arg_count(){println(host_arg_at(i))}
assert(host_env_count()>=3)
assert(len(host_env_at(host_env_count()))==0)"#),true,0),
   ("negative",source("assert(len(host_arg_at(-1))==0)\nassert(len(host_env_at(-1))==0)"),true,0),
   ("empty",source("assert(host_arg_count()==0 and host_env_count()==0)\nassert(len(host_arg_at(0))==0 and len(host_env_at(0))==0)\nassert(host_arg_count()==0 and host_env_count()==0)"),false,0),
   ("grammar",String::new(),false,0),
   ("environment",source(r#"assert(host_env_count()==7)
assert(host_env_at(0)=="=C:=C:\\cwd")
assert(host_env_at(1)=="A=first")
assert(host_env_at(2)=="A=second")
assert(host_env_at(3)=="a=lower")
assert(host_env_at(4)=="EMPTY=")
assert(host_env_at(5)=="NOEQUALS")
assert(host_env_at(6)=="ключ=😀")
assert(len(host_env_at(7))==0)
let first=host_env_at(1)
assert(host_env_count()==7 and first==host_env_at(1))"#),false,0),
   ("arg_invalid_utf16",source("assert(len(host_arg_at(0))==0)\nassert(host_arg_count()==-84)\nassert(host_arg_count()==-84)"),true,0),
   ("env_invalid_utf16",source("assert(len(host_env_at(0))==0)\nassert(host_env_count()==-84)\nassert(host_env_count()==-84)"),true,0),
   ("arg_oom",source("assert(host_arg_count()==-12)\nassert(len(host_arg_at(0))==0)\nassert(host_arg_count()==-12)"),false,0),
   ("env_oom",source("assert(host_env_count()==-12)\nassert(len(host_env_at(0))==0)\nassert(host_env_count()==-12)"),false,0),
   ("arg_source_failed",source("assert(host_arg_count()==-5)\nassert(host_arg_count()==-5)"),false,0),
   ("env_source_failed",source("assert(host_env_count()==-12)\nassert(host_env_count()==-12)"),false,0),
   ("arg_too_large",source("assert(host_arg_count()==-7)\nassert(host_arg_count()==-7)"),false,0),
   ("env_too_large",source("assert(host_env_count()==-7)\nassert(host_env_count()==-7)"),false,0),
   ("env_too_many",source("assert(host_env_count()==-7)\nassert(host_env_count()==-7)"),false,0),
   ("convert_failed",source("assert(host_arg_count()==-5)\nassert(len(host_arg_at(0))==0)"),false,0),
   ("overreported",source("assert(host_arg_count()==-5)\nassert(len(host_arg_at(0))==0)"),false,0),
   ("env_free_fatal",source("let count=host_env_count()\nreturn count"),false,103),
   ("arg_cleanup_fatal",source("let count=host_arg_count()\nreturn count"),false,103),
   ("env_cleanup_fatal",source("let count=host_env_count()\nreturn count"),false,103),
   ("large_environment",source("assert(host_env_count()==1)\nlet text=host_env_at(0)\nassert(len(text)==70005 and str_byte_at(text,70004)==90)\nassert(text==host_env_at(0))"),false,0),
   ("large_arguments",source("assert(host_arg_count()==12001)\nassert(host_arg_at(12000)==\"x\")\nassert(len(host_arg_at(12001))==0)"),false,0),
  ];
  let grammar=["probe","","a b","ab cd","quote\"here","a\\\"b","a\\b","unclosed value"];
  let mut g=format!("assert(host_arg_count()=={})\n",grammar.len());
  for (i,arg) in grammar.into_iter().enumerate(){g+=&format!("assert(host_arg_at({i})=={arg:?})\n");}
  cases.iter_mut().find(|c|c.0=="grammar").unwrap().1=source(&g);
  let mut out=Vec::new();
  for (tier_index,tier) in TIERS.into_iter().enumerate(){for (case,src,native,exit) in &cases{
   let art=if *case=="success"{golda::compile_file_with_options(&root.join("selfhost/r1/windows/context_probe.gld"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap()}
   else{golda::compile_source_with_options(src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{case}: {e:?}"))};
   for diagnostic in [false,true]{
    let bytes=if diagnostic{golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::WindowsX86_64,&CpuFeatures::baseline(),false,true).unwrap()}else{art.bytes.clone()};
    let name=format!("{case}-O{tier_index}-{}",if diagnostic{"diagnostic"}else{"normal"});let path=dir.join(format!("{name}.exe"));fs::write(&path,bytes).unwrap();
    out.push(Image{name,path,case:case.to_string(),native:*native,exit:*exit});
   }
  }}
  let records=out.iter().map(|r|format!(r#"{{"name":"{}","case":"{}","file":"{}.exe","native":{},"exit":{}}}"#,r.name,r.case,r.name,r.native,r.exit)).collect::<Vec<_>>().join(",\n");
  fs::write(dir.join("manifest.json"),format!(r#"{{"schema":"golda.windows-context.images.v1","native_windows_host":{},"records":[{}]}}"#,cfg!(all(target_os="windows",target_arch="x86_64")),records)).unwrap();out
 })
}
#[test]
fn windows_context_pe_imports_and_snapshot_relocations(){
 for image in images(){let b=fs::read(&image.path).unwrap();let names=imports(&b);assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);for name in ["GetCommandLineW","GetEnvironmentStringsW","FreeEnvironmentStringsW","WideCharToMultiByte"]{assert!(names.iter().any(|(n,_)|n==name));}}
 assert_eq!(images().len(),176);assert_eq!(images().iter().filter(|i|i.native).count(),40);
}
#[test]
fn windows_context_keeps_readonly_effect_and_target_guards(){
 for tier in TIERS{for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64]{
  for expr in ["host_arg_count()","host_env_count()","len(host_arg_at(0))","len(host_env_at(0))"]{golda::compile_source_with_options(&source(&format!("return {expr}")),target,CpuFeatures::baseline(),tier,None).unwrap();}
  for expr in ["host_arg_at(0)","host_env_at(0)"]{
   let bad=source(&format!("let raw={expr}\nlet data:&mut [u8]=fat_ptr_make(fat_ptr_raw_ptr(raw),len(raw))\ndata[0]=u8(90)"));assert!(golda::compile_source_with_options(&bad,target,CpuFeatures::baseline(),tier,None).is_err());
  }
  let bad="pure fn f()->int{return host_env_count()}\nfn main()->int{return f()}";
  assert!(golda::compile_source_with_options(bad,target,CpuFeatures::baseline(),tier,None).is_err());
 }
 for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{for expr in ["host_arg_count()","host_env_count()"]{assert_eq!(golda::compile_source_with_options(&source(&format!("return {expr}")),target,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");}}
 }
}
#[cfg(all(target_os="windows",target_arch="x86_64"))]
#[test]
fn native_windows_executes_context_images(){
 for image in images().iter().filter(|i|i.native){
  use std::os::windows::ffi::OsStringExt;
  let mut cmd=crate::spawn::executable_command(std::path::Path::new(&(&image.path)));
  cmd.args(["","space value","quote\"inside","back\\slash","ключ 😀"]).env_clear().env("GOLDA_CASE","значение 😀").env("EMPTY","").env("EQUALS","one=two");
  if image.case=="arg_invalid_utf16" {cmd.arg(std::ffi::OsString::from_wide(&[0xd800]));}
  if image.case=="env_invalid_utf16" {cmd.env("BAD",std::ffi::OsString::from_wide(&[0xdfff]));}
  let result=crate::spawn::try_output_command(&mut cmd, std::path::Path::new(&(&image.path))).unwrap();
  assert_eq!(result.status.code(),Some(image.exit),"{} {:?}",image.name,result.stderr);assert!(result.stderr.is_empty(),"{}",image.name);
  let expected=match image.case.as_str(){"success"=>"windows context probe ok\n","enumerate"=>"\nspace value\nquote\"inside\nback\\slash\nключ 😀\n",_=>""};assert_eq!(result.stdout,expected.as_bytes(),"{}",image.name);
  println!("WINDOWS_CONTEXT_NATIVE_PASS {}",image.name);
 }
}

#[path = "support/spawn.rs"]
mod spawn;
