#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};

#[path = "support/spawn.rs"]
mod spawn;
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn run(src:&str,label:&str){
 use std::os::unix::fs::PermissionsExt;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{label} {tier:?}: {e:?}"));
  let p=std::env::temp_dir().join(format!("golda-inotify-{}-{label}-{tier:?}",std::process::id()));
  std::fs::write(&p,art.bytes).unwrap();std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o700)).unwrap();
  let o=spawn::output_executable(&p);let _=std::fs::remove_file(p);
  assert_eq!(o.status.code(),Some(0),"{label} {tier:?}: {}",String::from_utf8_lossy(&o.stderr));
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_create_watch_read_remove(){
 let root=std::env::temp_dir().join(format!("golda-inotify-isolated-{}",std::process::id()));std::fs::create_dir(&root).unwrap();
 let path=root.to_str().unwrap();let bytes=path.bytes().map(|n|format!("u8({n})")).collect::<Vec<_>>().join(",");
 let src=r#"
fn main()->int {
 let path:[u8;PATHLEN]=[PATHBYTES]
 match std.os.inotify_open() {Err(e)=>return e,Ok(h)=>{
  let mut data:[u8;512]=[u8(99);512]
  match std.os.inotify_read(h,&mut data) {Err(e)=>assert(e == -11),_=>return 1}
  assert(data[0]==99 and data[511]==99)
  match std.os.inotify_add(h,&path,InotifyInterest::All) {Err(e)=>return e,Ok(w)=>{
   assert(std.os.inotify_remove(h,w).unwrap_or(-1)==0)
   match std.os.inotify_read(h,&mut data) {Err(e)=>return e,Ok(n)=>{
    match std.os.inotify_next(&data,n,0) {Err(e)=>return e,Ok(ev)=>{
     assert(ev.watch==w.value and (ev.mask & 32768)==32768 and ev.name_length==0 and ev.next_offset==n)
    }}
   }}
  }}
  assert(std.os.inotify_close(h).unwrap_or(-1)==0)
 }}
 return 0
}
"#.replace("PATHLEN",&path.len().to_string()).replace("PATHBYTES",&bytes);
 run(&src,"watch");std::fs::remove_dir(root).unwrap();
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_record_parser_rejects_malformed_and_preserves_offsets(){run(r#"
fn bad(b: &[u8], used:int, offset:int)->int {
 match std.os.inotify_next(b,used,offset) {Err(e)=>assert(e == -22),_=>return 1}
 return 0
}
fn main()->int {
 let mut b:[u8;48]=[u8(0);48]
 assert(bad(&b,-1,0)==0 and bad(&b,49,0)==0 and bad(&b,16,-1)==0)
 assert(bad(&b,15,0)==0 and bad(&b,16,17)==0 and bad(&b,16,1)==0)
 b[0]=u8(255); b[1]=u8(255); b[2]=u8(255); b[3]=u8(255)
 b[5]=u8(64); b[8]=u8(52); b[9]=u8(18); b[12]=u8(4)
 b[16]=u8(97); b[17]=u8(98); b[18]=u8(99); b[19]=u8(0)
 match std.os.inotify_next(&b,20,0) {Err(e)=>return e,Ok(ev)=>{
  assert(ev.watch == -1 and ev.mask==16384 and ev.cookie==4660)
  assert(std.os.inotify_event_is(ev,InotifyEventKind::QueueOverflow))
  assert(not std.os.inotify_event_is(ev,InotifyEventKind::Ignored))
  assert(ev.name_offset==16 and ev.name_length==3 and ev.next_offset==20)
 }}
 assert(bad(&b,19,0)==0)
 b[12]=u8(255); b[13]=u8(255); b[14]=u8(255); b[15]=u8(255); assert(bad(&b,48,0)==0)
 b[13]=u8(0); b[14]=u8(0); b[15]=u8(0)
 b[12]=u8(3); assert(bad(&b,20,0)==0)
 b[12]=u8(4); b[19]=u8(100); assert(bad(&b,20,0)==0)
 b[19]=u8(0)
 match std.os.inotify_next(&b,36,20) {Err(e)=>return e,Ok(ev)=>assert(ev.next_offset==36 and ev.name_length==0)}
 return 0
}
"#,"parse")}
#[test]
fn inotify_target_and_signature_contracts(){
 let pre="let h=new Inotify {value:0}; let path:[u8;1]=[u8(65)]; let w=new InotifyWatch {value:0,source:0}; let mut b:[u8;272]=[u8(0);272]; ";
 for expr in ["std.os.inotify_open()","std.os.inotify_add(h,&path,InotifyInterest::All)","std.os.inotify_remove(h,w)","std.os.inotify_read(h,&mut b)","std.os.inotify_next(&b,16,0)","std.os.inotify_event_is(new InotifyEvent {watch:0,mask:0,cookie:0,name_offset:0,name_length:0,next_offset:0},InotifyEventKind::QueueOverflow)","std.os.inotify_close(h)","linux_host_inotify_open(0)","linux_host_inotify_add(\"x\",0,1)","linux_host_inotify_remove(0,0)"] {
  let src=format!("fn main()->int {{ {pre} let x={expr}; return 0 }}");
  compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{expr}: {e:?}"));
  for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,target).err().unwrap().code,"E0902","{expr} {target:?}");}
 }
 for expr in ["linux_host_inotify_add(42,0,1)","linux_host_inotify_add(\"x\",true,1)","std.os.inotify_add(h,&path,1)"] {
  let src=format!("fn main()->int {{ {pre} let x={expr}; return 0 }}");assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_argument_validation(){run(r#"
fn main()->int {
 assert(linux_host_inotify_open(1)==-22)
 assert(linux_host_inotify_add("x",-1,1)==-22)
 assert(linux_host_inotify_add("x",0,0)==-22)
 assert(linux_host_inotify_add("x",0,4096)==-22)
 assert(linux_host_inotify_add("",0,1)==-22)
 assert(linux_host_inotify_remove(-1,1)==-22)
 assert(linux_host_inotify_remove(0,-1)==-22)
 match std.os.inotify_open() {Err(e)=>return e,Ok(h)=>{
  let nul:[u8;3]=[u8(47),u8(0),u8(120)]
  match std.os.inotify_add(h,&nul,InotifyInterest::All) {Err(e)=>assert(e == -22),_=>return 1}
  let allowed:[u8;4095]=[u8(65);4095]
  match std.os.inotify_add(h,&allowed,InotifyInterest::All) {Err(e)=>assert(e == -36),_=>return 5}
  let long:[u8;4096]=[u8(65);4096]
  match std.os.inotify_add(h,&long,InotifyInterest::All) {Err(e)=>assert(e == -22),_=>return 2}
  let mut short:[u8;271]=[u8(7);271]
  match std.os.inotify_read(h,&mut short) {Err(e)=>assert(e == -22),_=>return 3}
  assert(short[0]==7 and short[270]==7)
  let w=new InotifyWatch {value:1,source:-1}
  match std.os.inotify_remove(h,w) {Err(e)=>assert(e == -22),_=>return 4}
  assert(std.os.inotify_close(h).unwrap_or(-1)==0)
 }} return 0
}
"#,"validation")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_observes_real_named_events_and_cloexec(){
 use std::{io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,process::Stdio};
 for tier in TIERS {
  let root=std::env::temp_dir().join(format!("golda-inotify-dir-{}-{tier:?}",std::process::id()));std::fs::create_dir(&root).unwrap();
  let path=root.to_str().unwrap();let bytes=path.bytes().map(|n|format!("u8({n})")).collect::<Vec<_>>().join(",");
  let src=format!(r#"
fn check(data: &[u8], n:int, wd:int)->int {{
 let mut off=0; let mut created=0; let mut deleted=0
 while off<n {{
  match std.os.inotify_next(data,n,off) {{Err(e)=>return e,Ok(ev)=>{{
   assert(ev.watch==wd and ev.next_offset>off and ev.name_length==5)
   assert(data[ev.name_offset]==101 and data[ev.name_offset+2]==255 and data[ev.name_offset+4]==116)
   if (ev.mask & 256) != 0 {{created=1}}
   if (ev.mask & 512) != 0 {{deleted=1}}
   off=ev.next_offset
  }}}}
 }}
 assert(created==1 and deleted==1); return 0
}}
fn main()->int {{
 let path:[u8;{}]=[{}]
 match std.os.inotify_open() {{Err(e)=>return e,Ok(h)=>{{
  match std.os.inotify_add(h,&path,InotifyInterest::All) {{Err(e)=>return e,Ok(w)=>{{
   print_int(h.value); print("\n")
   let mut sync:[u8;1]=[u8(0)]; assert(host_read(0,&mut sync,0,1)==1)
   let mut data:[u8;1024]=[u8(0);1024]
   match std.os.inotify_read(h,&mut data) {{Err(e)=>return e,Ok(n)=>assert(check(&data,n,w.value)==0)}}
   assert(std.os.inotify_remove(h,w).unwrap_or(-1)==0)
  }}}}
  assert(std.os.inotify_close(h).unwrap_or(-1)==0)
 }}}} return 0
}}
"#,path.len(),bytes);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=root.join("program");
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child={
   let mut command=spawn::executable_command(&exe);
   command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
   spawn::spawn_command(&mut command,&exe)
 };
  let mut stdout=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();stdout.read_line(&mut line).unwrap();let fd:u32=line.trim().parse().unwrap();
  let info=std::fs::read_to_string(format!("/proc/{}/fdinfo/{fd}",child.id())).unwrap();let flags=u32::from_str_radix(info.lines().find_map(|l|l.strip_prefix("flags:\t")).unwrap(),8).unwrap();
  assert_ne!(flags & 0o2000000,0);assert_ne!(flags & 0o4000,0);
  use std::os::unix::ffi::OsStringExt;
  let event=root.join(std::ffi::OsString::from_vec(vec![101,118,255,110,116]));std::fs::write(&event,b"data").unwrap();std::fs::remove_file(event).unwrap();
  child.stdin.take().unwrap().write_all(b"x").unwrap();let out=child.wait_with_output().unwrap();assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  std::fs::remove_file(exe).unwrap();std::fs::remove_dir(root).unwrap();
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_eintr_retry_and_no_retry_policies(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 let path:[u8;4]=[u8(47),u8(116),u8(109),u8(112)]
 match std.os.inotify_open() {Err(e)=>assert(e == -4),_=>return 1}
 match std.os.inotify_open() {Err(e)=>return e,Ok(h)=>{
  match std.os.inotify_add(h,&path,InotifyInterest::All) {Err(e)=>assert(e == -4),_=>return 2}
  match std.os.inotify_add(h,&path,InotifyInterest::All) {Err(e)=>return e,Ok(w)=>{
   match std.os.inotify_remove(h,w) {Err(e)=>assert(e == -4),_=>return 3}
   assert(std.os.inotify_remove(h,w).unwrap_or(-1)==0)
   let mut data:[u8;272]=[u8(0);272]
   match std.os.inotify_read(h,&mut data) {Err(e)=>return e,Ok(n)=>assert(n>=16)}
  }}
  match std.os.inotify_close(h) {Err(e)=>assert(e == -4),_=>return 4}
 }} return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-inotify-eintr-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_inotify_fault.py")).arg(&report).arg(&exe).output().unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"calls\": {\"open\": 2, \"add\": 2, \"remove\": 2, \"read\": 2, \"close\": 1}"),"{stats}");
  let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);
 }
}
#[test]
fn stage8_raw_sir_string_provenance_and_target_gates(){
 use golda::{ast::{SirExpr as E,SirStmt as S},stdlib::StdFn,sir_verify::{verify_program,verify_target}};
 let mut p=golda::compile_to_sir_with_tier("fn main()->int { return 0 }",OptTier::O0).unwrap();p.strings.push("x".into());let index=p.strings.len()-1;
 for func in [StdFn::HostInotifyAdd,StdFn::HostMemfdCreate] {
  let mk=|arg:E| E::StdCall {func,args:if func==StdFn::HostInotifyAdd {vec![arg,E::Int(0),E::Int(1)]} else {vec![arg]}};
  p.funcs[0].body=vec![S::Return(Some(mk(E::StrId(index))))];
  verify_program(&p).unwrap_or_else(|e|panic!("{func:?}: {e:?}"));verify_target(&p,TargetOs::LinuxX86_64).unwrap();
  for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {assert_eq!(verify_target(&p,target).unwrap_err().code,"E0902");}
  let forged=E::StdCall {func:StdFn::FatPtrMake,args:vec![E::Int(1),E::Int(50)]};
  p.funcs[0].body=vec![S::Return(Some(mk(forged)))];assert_eq!(verify_program(&p).unwrap_err().code,"E0901","{func:?}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_accepts_non_utf8_paths_and_repeated_cleanup(){
 use std::{os::unix::{ffi::OsStringExt,fs::PermissionsExt},process::Command};
 let mut name=format!("golda-inotify-bytes-{}-",std::process::id()).into_bytes();name.push(0xff);
 let root=std::env::temp_dir().join(std::ffi::OsString::from_vec(name));std::fs::create_dir(&root).unwrap();
 use std::os::unix::ffi::OsStrExt;
 let path=root.as_os_str().as_bytes();let bytes=path.iter().map(|n|format!("u8({n})")).collect::<Vec<_>>().join(",");
 let src=format!(r#"fn main()->int {{
 let path:[u8;{}]=[{}]
 for i in 0..100 {{
  match std.os.inotify_open() {{Err(e)=>return e,Ok(h)=>{{
   match std.os.inotify_add(h,&path,InotifyInterest::CreateDelete) {{Err(e)=>return e,Ok(w)=>assert(std.os.inotify_remove(h,w).unwrap_or(-1)==0)}}
   assert(std.os.inotify_close(h).unwrap_or(-1)==0)
  }}}}
 }} return 0
}}"#,path.len(),bytes);
 for tier in TIERS {
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=root.join(format!("exe-{tier:?}"));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_fd_limit.py")).arg(&exe).output().unwrap();assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));std::fs::remove_file(exe).unwrap();
 }
 std::fs::remove_dir(root).unwrap();
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn typed_inotify_event_kinds_cover_kernel_bits(){run(r#"
fn check(mask:int, kind:InotifyEventKind)->int {
 let yes=new InotifyEvent {watch:1,mask:mask,cookie:0,name_offset:0,name_length:0,next_offset:0}
 let no=new InotifyEvent {watch:1,mask:0,cookie:0,name_offset:0,name_length:0,next_offset:0}
 assert(std.os.inotify_event_is(yes,kind)); assert(not std.os.inotify_event_is(no,kind)); return 0
}
fn first()->int {
 assert(check(1,InotifyEventKind::Access)==0); assert(check(2,InotifyEventKind::Modify)==0)
 assert(check(4,InotifyEventKind::Attributes)==0); assert(check(8,InotifyEventKind::CloseWrite)==0)
 assert(check(16,InotifyEventKind::CloseNoWrite)==0); assert(check(32,InotifyEventKind::Open)==0)
 assert(check(64,InotifyEventKind::MovedFrom)==0); assert(check(128,InotifyEventKind::MovedTo)==0)
 return 0
}
fn second()->int {
 assert(check(256,InotifyEventKind::Create)==0); assert(check(512,InotifyEventKind::Delete)==0)
 assert(check(1024,InotifyEventKind::DeleteSelf)==0); assert(check(2048,InotifyEventKind::MoveSelf)==0)
 assert(check(8192,InotifyEventKind::Unmount)==0); assert(check(16384,InotifyEventKind::QueueOverflow)==0)
 assert(check(32768,InotifyEventKind::Ignored)==0); assert(check(1073741824,InotifyEventKind::IsDirectory)==0)
 return 0
}
fn main()->int { assert(first()==0); assert(second()==0); return 0 }
"#,"kinds")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_parser_differential_hostile_records(){
 use std::{io::Write,os::unix::fs::PermissionsExt,process::Stdio};
 fn expected(b:&[u8;64],used:usize,off:usize)->String {
  if used>64 || off>used || used-off<16 {return "-22".into()}
  let u=|i:usize|u32::from_le_bytes(b[i..i+4].try_into().unwrap());
  let wd=u(off) as i32;let mask=u(off+4);let cookie=u(off+8);let n=u(off+12) as usize;
  if n>used-off-16 || n%4!=0 {return "-22".into()}
  let namelen=if n==0 {0} else {match b[off+16..off+16+n].iter().position(|&c|c==0){Some(n)=>n,None=>return "-22".into()}};
  format!("{wd} {mask} {cookie} {} {namelen} {}",off+16,off+16+n)
 }
 let mut input=Vec::new();let mut reference=Vec::new();let mut rng=0x7f12_3456u32;
 for case in 0..80 {
  let mut data=[0u8;64];
  for byte in &mut data {rng^=rng<<13;rng^=rng>>17;rng^=rng<<5;*byte=(rng&255) as u8;}
  let off=(case%9) as usize;let n=((case%6)*4) as usize;
  data[off+12..off+16].copy_from_slice(&(n as u32).to_le_bytes());
  let used=match case%7 {0=>off+15,1=>off+16+n.saturating_sub(1),2=>65,_=>off+16+n};
  if n>0 && case%3!=0 {data[off+16+n/2]=0;}
  input.push(used as u8);input.push(off as u8);input.extend_from_slice(&data);
  reference.push(expected(&data,used,off));
 }
 let src=r#"fn main()->int {
 for case in 0..80 {
  let mut bytes:[u8;66]=[u8(0);66]; let mut done=0
  while done<66 { let n=host_read(0,&mut bytes,done,66-done); if n<=0 {return 1}; done=done+n }
  let used=i64(bytes[0]); let off=i64(bytes[1]); let view:&[u8]=&bytes; let data=view.slice(2,66)
  match std.os.inotify_next(data,used,off) {
   Err(e)=>{print_int(e); print("\n")},
   Ok(v)=>{
    print_int(v.watch); print(" "); print_int(v.mask); print(" "); print_int(v.cookie); print(" ")
    print_int(v.name_offset); print(" "); print_int(v.name_length); print(" "); print_int(v.next_offset); print("\n")
   },
  }
 } return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-inotify-fuzz-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child={
   let mut command=spawn::executable_command(&exe);
   command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
   spawn::spawn_command(&mut command,&exe)
 };child.stdin.take().unwrap().write_all(&input).unwrap();
  let out=child.wait_with_output().unwrap();assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  let text=String::from_utf8(out.stdout).unwrap();let actual:Vec<_>=text.lines().collect();assert_eq!(actual,reference,"{tier:?}");let _=std::fs::remove_file(exe);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn inotify_rewatch_replaces_mask_on_same_inode(){
 use std::{io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,process::Stdio};
 for tier in TIERS {
  let root=std::env::temp_dir().join(format!("golda-inotify-rewatch-{}-{tier:?}",std::process::id()));std::fs::create_dir(&root).unwrap();
  let path=root.to_str().unwrap();let bytes=path.bytes().map(|n|format!("u8({n})")).collect::<Vec<_>>().join(",");
  let src=format!(r#"fn main()->int {{
 let path:[u8;{}]=[{}]
 match std.os.inotify_open() {{Err(e)=>return e,Ok(h)=>{{
  match std.os.inotify_add(h,&path,InotifyInterest::CreateDelete) {{Err(e)=>return e,Ok(a)=>{{
   match std.os.inotify_add(h,&path,InotifyInterest::Modify) {{Err(e)=>return e,Ok(b)=>{{
    assert(a.value==b.value); print("ready\n")
    let mut sync:[u8;1]=[u8(0)]; assert(host_read(0,&mut sync,0,1)==1)
    let mut data:[u8;512]=[u8(0);512]
    match std.os.inotify_read(h,&mut data) {{Err(e)=>return e,Ok(n)=>{{
     match std.os.inotify_next(&data,n,0) {{Err(e)=>return e,Ok(ev)=>{{
      assert(ev.watch==b.value and std.os.inotify_event_is(ev,InotifyEventKind::Modify))
      assert(not std.os.inotify_event_is(ev,InotifyEventKind::Create))
     }}}}
    }}}}
    assert(std.os.inotify_remove(h,b).unwrap_or(-1)==0)
   }}}}
  }}}}
  assert(std.os.inotify_close(h).unwrap_or(-1)==0)
 }}}} return 0
}}"#,path.len(),bytes);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=root.join("program");
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child={
   let mut command=spawn::executable_command(&exe);
   command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
   spawn::spawn_command(&mut command,&exe)
 };
  let mut stdout=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();stdout.read_line(&mut line).unwrap();assert_eq!(line,"ready\n");
  let file=root.join("modified");std::fs::write(&file,b"payload").unwrap();child.stdin.take().unwrap().write_all(b"x").unwrap();
  let out=child.wait_with_output().unwrap();assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  std::fs::remove_file(file).unwrap();std::fs::remove_file(exe).unwrap();std::fs::remove_dir(root).unwrap();
 }
}
#[test]
fn specialized_ipc_rejects_stale_borrowed_names(){
 for call in ["std.os.inotify_add(new Inotify {value:0},view,InotifyInterest::All)","std.os.memfd_open(view)","linux_host_inotify_add(bytes_as_str(view),0,1)","linux_host_memfd_create(bytes_as_str(view))"] {
  let bad=format!("fn main()->int {{ let b=alloc_buf(8); let view:&[u8]=buf_slice(b,8); free_buf(b); let x={call}; return 0 }}");
  let good=format!("fn main()->int {{ let b=alloc_buf(8); let view:&[u8]=buf_slice(b,8); let x={call}; free_buf(b); return 0 }}");
  for tier in [OptTier::O0,OptTier::O2] {
   compile(&good,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("valid {tier:?} {call}: {e:?}"));
   let error=compile(&bad,tier,TargetOs::LinuxX86_64).err().unwrap_or_else(||panic!("stale {tier:?}: {call}"));
   assert_eq!(error.code,"E0901","{tier:?}: {call}: {error:?}");
  }
 }
}
