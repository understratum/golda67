#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn supports_user_xattr(path: &std::path::Path) -> bool {
    use std::process::Command;
    let result = Command::new("python3").arg("-c").arg(r#"import errno, os, sys
try:
    os.setxattr(sys.argv[1], b'user.golda_probe', b'')
    os.removexattr(sys.argv[1], b'user.golda_probe')
except OSError as error:
    if error.errno in (errno.EOPNOTSUPP, errno.ENOSYS):
        sys.exit(77)
    raise
"#).arg(path).status().expect("xattr filesystem probe requires python3");
    if result.code() == Some(77) { eprintln!("skipping xattr filesystem integration: user xattrs unsupported"); return false; }
    assert!(result.success(), "xattr filesystem probe failed: {result}");
    true
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn xattr_roundtrip_and_parser_all_tiers(){
 use std::{os::unix::{ffi::OsStrExt,fs::PermissionsExt},process::Command};
 let root=std::env::temp_dir().join(format!("golda-xattr-{}",std::process::id()));std::fs::create_dir(&root).unwrap();
 for tier in TIERS {
  let file=root.join(format!("data-{tier:?}"));std::fs::write(&file,b"payload").unwrap();
  if !supports_user_xattr(&file) { std::fs::remove_dir_all(root).unwrap(); return; }
  let path=file.as_os_str().as_bytes();let bytes=path.iter().map(|n|format!("u8({n})")).collect::<Vec<_>>().join(",");
  let src=format!(r#"
fn sizes(fd:int,name:&[u8])->int {{
 let mut dummy:[u8;1]=[u8(88)]
 let out:&mut[u8]=&mut dummy
 assert(std.os.xattr_get(fd,name,out.slice(0,0)).unwrap_or(-1)==4)
 assert(dummy[0]==88)
 let out2:&mut[u8]=&mut dummy
 assert(std.os.xattr_list(fd,out2.slice(0,0)).unwrap_or(-1)>=11)
 assert(dummy[0]==88)
 return 0
}}
fn operate(fd:int)->int {{
 let name:[u8;10]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(103),u8(111),u8(108),u8(100),u8(97)]
 let value:[u8;4]=[u8(1),u8(0),u8(255),u8(7)]
 assert(std.os.xattr_set(fd,&name,&value,XattrSetMode::Create).unwrap_or(-1)==0)
 assert(sizes(fd,&name)==0)
 match std.os.xattr_set(fd,&name,&value,XattrSetMode::Create) {{Err(e)=>assert(e == -17),_=>return 1}}
 let mut data:[u8;8]=[u8(99);8]
 assert(std.os.xattr_get(fd,&name,&mut data).unwrap_or(-1)==4)
 assert(data[0]==1 and data[1]==0 and data[2]==255 and data[3]==7 and data[4]==99)
 let mut short:[u8;2]=[u8(77);2]
 match std.os.xattr_get(fd,&name,&mut short) {{Err(e)=>assert(e == -34),_=>return 2}}
 assert(short[0]==77 and short[1]==77)
 assert(std.os.xattr_set(fd,&name,&value,XattrSetMode::Replace).unwrap_or(-1)==0)
 let mut listed:[u8;256]=[u8(0);256]
 let n=std.os.xattr_list(fd,&mut listed).unwrap_or(-1); assert(n>=11)
 let mut cursor=0
 let mut found=false
 while cursor<n {{
  match std.os.xattr_list_next(&listed,n,cursor) {{Err(e)=>return e,Ok(entry)=>{{
   if entry.length==10 {{
    let mut i=0
    let mut equal=true
    while i<10 {{ if get_or(listed,entry.offset+i,u8(0))!=get_or(name,i,u8(0)) {{ equal=false }}; i=i+1 }}
    if equal {{ found=true }}
   }}
   cursor=entry.next_offset
  }}}}
 }}
 assert(found)
 let empty:&[u8]=&value
 assert(std.os.xattr_set(fd,&name,empty.slice(0,0),XattrSetMode::Replace).unwrap_or(-1)==0)
 assert(std.os.xattr_get(fd,&name,&mut data).unwrap_or(-1)==0)
 assert(std.os.xattr_remove(fd,&name).unwrap_or(-1)==0)
 match std.os.xattr_get(fd,&name,&mut data) {{Err(e)=>assert(e == -61),_=>return 3}}
 match std.os.xattr_remove(fd,&name) {{Err(e)=>assert(e == -61),_=>return 4}}
 return 0
}}
fn main()->int {{
 let path:[u8;{}]=[{}]
 let fd=std.os.open_bytes(&path,OpenMode::ReadOnly).unwrap_or(-1); assert(fd>=0)
 let result=operate(fd); assert(std.os.close(fd).unwrap_or(-1)==0); return result
}}
"#,path.len(),bytes);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=root.join(format!("program-{tier:?}"));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
 }
 std::fs::remove_dir_all(root).unwrap();
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn xattr_validation_and_list_parser_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn main()->int {
 let bad:[u8;6]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(0)]
 let wrong:[u8;6]=[u8(111),u8(116),u8(104),u8(101),u8(114),u8(46)]
 let value:[u8;1]=[u8(3)]; let mut output:[u8;2]=[u8(88);2]
 match std.os.xattr_set(0,&bad,&value,XattrSetMode::Upsert) {Err(e)=>assert(e == -22),_=>return 1}
 match std.os.xattr_get(0,&wrong,&mut output) {Err(e)=>assert(e == -22),_=>return 2}
 assert(output[0]==88 and output[1]==88)
 match std.os.xattr_remove(0,&bad) {Err(e)=>assert(e == -22),_=>return 3}
 assert(linux_host_xattr_set("user.x",&value,0,3)==-22)
 assert(linux_host_xattr_remove("user.x",-1)==-22)
 assert(linux_host_xattr_list(-1,&mut output)==-22)
 let good:[u8;6]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(120)]
 match std.os.xattr_get(2147483647,&good,&mut output) {Err(e)=>assert(e == -9),_=>return 7}
 assert(output[0]==88 and output[1]==88)
 match std.os.xattr_set(2147483647,&good,&value,XattrSetMode::Upsert) {Err(e)=>assert(e == -9),_=>return 8}
 match std.os.xattr_remove(2147483647,&good) {Err(e)=>assert(e == -9),_=>return 9}
 match std.os.xattr_list(2147483647,&mut output) {Err(e)=>assert(e == -9),_=>return 10}
 let b:[u8;6]=[u8(97),u8(98),u8(0),u8(120),u8(0),u8(99)]
 match std.os.xattr_list_next(&b,5,0) {Err(e)=>return e,Ok(n)=>assert(n.offset==0 and n.length==2 and n.next_offset==3)}
 match std.os.xattr_list_next(&b,5,3) {Err(e)=>return e,Ok(n)=>assert(n.offset==3 and n.length==1 and n.next_offset==5)}
 match std.os.xattr_list_next(&b,6,5) {Err(e)=>assert(e == -22),_=>return 4}
 match std.os.xattr_list_next(&b,5,2) {Err(e)=>assert(e == -22),_=>return 5}
 match std.os.xattr_list_next(&b,7,0) {Err(e)=>assert(e == -22),_=>return 6}
 return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-xattr-validate-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let _=std::fs::remove_file(exe);
 }
}
#[test]
fn xattr_types_target_and_borrow_lifetimes_are_sealed(){
 let pre="let name:[u8;6]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(120)]; let mut out:[u8;4]=[u8(0);4]; ";
 for expr in ["std.os.xattr_get(0,&name,&mut out)","std.os.xattr_set(0,&name,&name,XattrSetMode::Upsert)","std.os.xattr_remove(0,&name)","std.os.xattr_list(0,&mut out)","std.os.xattr_list_next(&out,1,0)","linux_host_xattr_get(\"user.x\",&mut out,0)","linux_host_xattr_remove(\"user.x\",0)"] {
  let src=format!("fn main()->int {{ {pre} let v={expr}; return 0 }}");
  compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{expr}: {e:?}"));
  for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,target).err().unwrap().code,"E0902","{expr} {target:?}");}
 }
 for expr in ["std.os.xattr_get(0,&name,&out)","std.os.xattr_set(0,&name,&name,1)","linux_host_xattr_get(1,&mut out,0)","linux_host_xattr_list(0,&out)"] {
  let src=format!("fn main()->int {{ {pre} let v={expr}; return 0 }}");assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");
 }
 for expr in ["std.os.xattr_get(0,view,&mut out)","std.os.xattr_set(0,view,view,XattrSetMode::Upsert)","std.os.xattr_remove(0,view)"] {
  let src=format!("fn main()->int {{ let b=alloc_buf(8); let view:&[u8]=buf_slice(b,8); free_buf(b); let mut out:[u8;2]=[u8(0);2]; let v={expr}; return 0 }}");
  assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn xattr_eintr_policy_all_tiers(){
 use std::{os::unix::{ffi::OsStrExt,fs::PermissionsExt},process::Command};
 let root=std::env::temp_dir().join(format!("golda-xattr-eintr-{}",std::process::id()));std::fs::create_dir(&root).unwrap();
 for tier in TIERS {
  let file=root.join(format!("data-{tier:?}"));std::fs::write(&file,b"").unwrap();
  if !supports_user_xattr(&file) { std::fs::remove_dir_all(root).unwrap(); return; }
  let path=file.as_os_str().as_bytes();let bytes=path.iter().map(|n|format!("u8({n})")).collect::<Vec<_>>().join(",");
  let src=format!(r#"fn main()->int {{
 let path:[u8;{}]=[{}]
 let name:[u8;6]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(120)]
 let data:[u8;1]=[u8(42)]
 let fd=std.os.open_bytes(&path,OpenMode::ReadOnly).unwrap_or(-1); assert(fd>=0)
 match std.os.xattr_set(fd,&name,&data,XattrSetMode::Upsert) {{Err(e)=>assert(e == -4),_=>return 1}}
 assert(std.os.xattr_set(fd,&name,&data,XattrSetMode::Upsert).unwrap_or(-1)==0)
 let mut out:[u8;16]=[u8(99);16]
 assert(std.os.xattr_get(fd,&name,&mut out).unwrap_or(-1)==1 and out[0]==42)
 assert(std.os.xattr_list(fd,&mut out).unwrap_or(-1)==7)
 match std.os.xattr_remove(fd,&name) {{Err(e)=>assert(e == -4),_=>return 2}}
 assert(std.os.xattr_remove(fd,&name).unwrap_or(-1)==0)
 assert(std.os.close(fd).unwrap_or(-1)==0); return 0
}}"#,path.len(),bytes);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=root.join(format!("program-{tier:?}"));let report=root.join(format!("report-{tier:?}"));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_xattr_fault.py")).arg(&report).arg(&exe).output().unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let stats=std::fs::read_to_string(&report).unwrap();
  assert!(stats.contains("\"calls\": {\"set\": 2, \"get\": 2, \"list\": 2, \"remove\": 2}"),"{stats}");
 }
 std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn raw_sir_xattr_rejects_forged_strings_and_buffers(){
 use golda::{ast::{SirExpr as E,SirStmt as S},stdlib::StdFn,sir_verify::{verify_program,verify_target}};
 let mut p=golda::compile_to_sir_with_tier("fn main()->int { return 0 }",OptTier::O0).unwrap();p.strings.push("user.x".into());let index=p.strings.len()-1;
 p.funcs[0].body=vec![S::Return(Some(E::StdCall {func:StdFn::HostXattrRemove,args:vec![E::StrId(index),E::Int(0)]}))];
 verify_program(&p).unwrap();verify_target(&p,TargetOs::LinuxX86_64).unwrap();
 for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {assert_eq!(verify_target(&p,target).unwrap_err().code,"E0902");}
 let forged=||E::StdCall {func:StdFn::FatPtrMake,args:vec![E::Int(1),E::Int(16)]};
 for (func,args) in [(StdFn::HostXattrRemove,vec![forged(),E::Int(0)]),(StdFn::HostXattrList,vec![E::Int(0),forged()]),(StdFn::HostXattrGet,vec![E::StrId(index),forged(),E::Int(0)]),(StdFn::HostXattrSet,vec![E::StrId(index),forged(),E::Int(0),E::Int(0)])] {
  p.funcs[0].body=vec![S::Return(Some(E::StdCall {func,args}))];assert_eq!(verify_program(&p).unwrap_err().code,"E0901","{func:?}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn xattr_rejects_oversize_buffers_before_kernel_access(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn main()->int {
 let name:[u8;6]=[u8(117),u8(115),u8(101),u8(114),u8(46),u8(120)]
 let large=alloc_buf(65537)
 let view:&[u8]=buf_slice(large,65537)
 match std.os.xattr_set(0,&name,view,XattrSetMode::Upsert) {Err(e)=>assert(e == -22),_=>assert(false)}
 let output:&mut[u8]=buf_slice(large,65537)
 match std.os.xattr_get(0,&name,output) {Err(e)=>assert(e == -22),_=>assert(false)}
 let list:&mut[u8]=buf_slice(large,65537)
 match std.os.xattr_list(0,list) {Err(e)=>assert(e == -22),_=>assert(false)}
 free_buf(large)
 let long:[u8;256]=[u8(65);256]; let data:[u8;1]=[u8(3)]
 match std.os.xattr_set(0,&long,&data,XattrSetMode::Upsert) {Err(e)=>assert(e == -22),_=>return 4}
 return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-xattr-oversize-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let _=std::fs::remove_file(exe);
 }
}

#[path = "support/spawn.rs"]
mod spawn;
