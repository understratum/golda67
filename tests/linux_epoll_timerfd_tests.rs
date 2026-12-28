#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn run(src:&str,label:&str){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{label} {tier:?}: {e:?}"));
  let p=std::env::temp_dir().join(format!("golda-epoll-{}-{label}-{tier:?}",std::process::id()));
  std::fs::write(&p,art.bytes).unwrap();std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o700)).unwrap();
  let o=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&p))), std::path::Path::new(&(&p))).unwrap();let _=std::fs::remove_file(p);
  assert_eq!(o.status.code(),Some(0),"{label} {tier:?}: {}",String::from_utf8_lossy(&o.stderr));
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn epoll_lifecycle_readiness_and_event_echo(){run(r#"
fn main()->int {
 match std.os.epoll_open() {Err(e)=>return e,Ok(ep)=>{
  match std.os.eventfd_open(EventFdMode::Counter,u32(0)) {Err(e)=>return e,Ok(ef)=>{
   let interest=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
   match std.os.epoll_add(ep,ef.value,interest) {Err(e)=>return e,Ok(_)=>{}}
   let mut none:[u8;32]=[u8(7);32]
   match std.os.epoll_wait(ep,&mut none,0) {Err(e)=>return e,Ok(n)=>assert(n==0 and none[0]==7 and none[31]==7)}
   match std.os.eventfd_write(ef,u64(1)) {Err(e)=>return e,_=>{}}
   let mut out:[u8;64]=[u8(0);64]
   match std.os.epoll_wait(ep,&mut out,2000) {Err(e)=>return e,Ok(n)=>{
    assert(n==1)
    match std.os.epoll_event_at(&out,1,0) {Err(e)=>return e,Ok(ev)=>{
     assert(ev.fd==ef.value and ev.mask==1)
     assert(std.os.epoll_event_is(ev,EpollEventKind::Read))
     assert(not std.os.epoll_event_is(ev,EpollEventKind::Write))
     assert(not std.os.epoll_event_is(ev,EpollEventKind::Priority))
    }}
   }}
   match std.os.epoll_remove(ep,ef.value) {Err(e)=>return e,Ok(_)=>{}}
   assert(std.os.eventfd_close(ef).unwrap_or(-1)==0)
  }}
  assert(std.os.epoll_close(ep).unwrap_or(-1)==0)
 }}
 return 0
}
"#,"lifecycle")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn epoll_argument_validation_raw_intrinsics(){run(r#"
fn main()->int {
 assert(linux_host_epoll_open(1)==-22)
 assert(linux_host_epoll_ctl(-1,1,0,1)==-22)
 assert(linux_host_epoll_ctl(0,0,0,1)==-22)
 assert(linux_host_epoll_ctl(0,4,0,1)==-22)
 assert(linux_host_epoll_ctl(0,1,-1,1)==-22)
 assert(linux_host_epoll_ctl(0,1,0,-1)==-22)
 assert(linux_host_epoll_ctl(0,1,0,4294967296)==-22)
 let mut tiny:[u8;11]=[u8(0);11]
 let mut b:[u8;64]=[u8(0);64]
 assert(linux_host_epoll_wait(0,&mut tiny,0)==-22)
 assert(linux_host_epoll_wait(-1,&mut b,0)==-22)
 assert(linux_host_epoll_wait(0,&mut b,-2)==-22)
 assert(linux_host_epoll_wait(0,&mut b,2147483648)==-22)
 let mut m8:[u8;8]=[u8(0);8]
 let mut m7:[u8;7]=[u8(0);7]
 assert(linux_host_epoll_pwait(-1,&mut b,0,&m8)==-22)
 assert(linux_host_epoll_pwait(0,&mut b,0,&m7)==-22)
 assert(linux_host_epoll_pwait(0,&mut b,-2,&m8)==-22)
 assert(linux_host_timerfd_create(2,0)==-22)
 assert(linux_host_timerfd_create(1,2)==-22)
 assert(linux_host_timerfd_settime(-1,0,1,0)==-22)
 assert(linux_host_timerfd_settime(0,2,1,0)==-22)
 assert(linux_host_timerfd_settime(0,0,-1,0)==-22)
 assert(linux_host_timerfd_settime(0,0,0,-1)==-22)
 let mut b32:[u8;32]=[u8(0);32]
 let mut short:[u8;31]=[u8(0);31]
 assert(linux_host_timerfd_gettime(-1,&mut b32)==-22)
 assert(linux_host_timerfd_gettime(0,&mut short)==-22)
 return 0
}
"#,"raw_validation")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn epoll_kernel_error_transitions(){run(r#"
fn main()->int {
 match std.os.epoll_open() {Err(e)=>return e,Ok(ep)=>{
  let empty=new EpollInterest {read:false,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
  match std.os.epoll_add(ep,0,empty) {Err(e)=>assert(e == -22),_=>return 1}
  let ok=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
  match std.os.epoll_add(ep,-1,ok) {Err(e)=>assert(e == -22),_=>return 2}
  match std.os.eventfd_open(EventFdMode::Counter,u32(1)) {Err(e)=>return e,Ok(ef)=>{
   match std.os.eventfd_open(EventFdMode::Counter,u32(1)) {Err(e)=>return e,Ok(other)=>{
    match std.os.epoll_add(ep,ef.value,ok) {Err(e)=>return e,Ok(_)=>{}}
    match std.os.epoll_add(ep,ef.value,ok) {Err(e)=>assert(e == -17),_=>return 3}
    match std.os.epoll_add(ep,ep.value,ok) {Err(e)=>assert(e == -22),_=>return 4}
    match std.os.epoll_remove(ep,other.value) {Err(e)=>assert(e == -2),_=>return 5}
    match std.os.epoll_remove(ep,ef.value) {Err(e)=>return e,Ok(_)=>{}}
    assert(std.os.eventfd_close(other).unwrap_or(-1)==0)
    assert(std.os.eventfd_close(ef).unwrap_or(-1)==0)
   }}
  }}
  assert(std.os.epoll_close(ep).unwrap_or(-1)==0)
 }}
 return 0
}
"#,"kernel_errors")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn epoll_wait_guards_and_stale_handles(){run(r#"
fn main()->int {
 match std.os.epoll_open() {Err(e)=>return e,Ok(ep)=>{
  let mut tiny2:[u8;11]=[u8(7);11]
  match std.os.epoll_wait(ep,&mut tiny2,0) {Err(e)=>assert(e == -22),_=>return 6}
  match std.os.epoll_wait(ep,&mut tiny2,-2) {Err(e)=>assert(e == -22),_=>return 7}
  match std.os.epoll_wait(ep,&mut tiny2,2147483648) {Err(e)=>assert(e == -22),_=>return 8}
  let blocked:[Signal;1]=[Signal::Interrupt]
  let mut b:[u8;64]=[u8(0);64]
  match std.os.epoll_pwait(ep,&mut b,0,&blocked) {Err(e)=>return e,Ok(n)=>assert(n==0)}
  assert(std.os.epoll_close(ep).unwrap_or(-1)==0)
  match std.os.epoll_wait(ep,&mut b,0) {Err(e)=>assert(e == -9),_=>return 9}
  match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
   match std.os.timerfd_settime(tf,TimerWhen::Relative,1000000,0) {Err(e)=>return e,Ok(_)=>{}}
   assert(std.os.timerfd_close(tf).unwrap_or(-1)==0)
   match std.os.timerfd_gettime(tf) {Err(e)=>assert(e == -9),_=>return 10}
   match std.os.timerfd_settime(tf,TimerWhen::Relative,1,0) {Err(e)=>assert(e == -9),_=>return 11}
  }}
 }}
 return 0
}
"#,"stale_guards")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn timerfd_settime_arm_disarm_and_gettime(){run(r#"
fn main()->int {
 match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
  match std.os.timerfd_settime(tf,TimerWhen::Relative,1000000,0) {Err(e)=>return e,Ok(_)=>{}}
  match std.os.timerfd_gettime(tf) {Err(e)=>return e,Ok(v)=>assert(v.remaining_ns>0 and v.remaining_ns<=1000000 and v.interval_ns==0)}
  match std.os.timerfd_settime(tf,TimerWhen::Relative,0,0) {Err(e)=>return e,Ok(_)=>{}}
  match std.os.timerfd_gettime(tf) {Err(e)=>return e,Ok(v)=>assert(v.remaining_ns==0 and v.interval_ns==0)}
  assert(std.os.timerfd_close(tf).unwrap_or(-1)==0)
 }}
 return 0
}
"#,"armset")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn timerfd_expiration_readiness_via_epoll_and_read(){run(r#"
fn expirations(c: &[u8])->int {
 let mut cnt=0
 for i in 0..8 {cnt=cnt | (i64(c[i]) << (i*8))}
 return cnt
}
fn main()->int {
 match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
  match std.os.timerfd_settime(tf,TimerWhen::Relative,1000000,0) {Err(e)=>return e,Ok(_)=>{}}
  match std.os.epoll_open() {Err(e)=>return e,Ok(ep)=>{
   let interest=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
   match std.os.epoll_add(ep,tf.value,interest) {Err(e)=>return e,Ok(_)=>{}}
   let mut out:[u8;64]=[u8(0);64]
   match std.os.epoll_wait(ep,&mut out,2000) {Err(e)=>return e,Ok(n)=>{
    assert(n==1)
    match std.os.epoll_event_at(&out,1,0) {Err(e)=>return e,Ok(ev)=>assert(ev.fd==tf.value and ev.mask==1)}
   }}
   assert(std.os.epoll_close(ep).unwrap_or(-1)==0)
  }}
  let mut c:[u8;8]=[u8(0);8]
  match std.os.read_some(tf.value,&mut c,0,8) {Err(e)=>return e,Ok(n)=>assert(n==8 and expirations(&c)==1)}
  assert(std.os.timerfd_close(tf).unwrap_or(-1)==0)
 }}
 return 0
}
"#,"armread")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn timerfd_periodic_absolute_and_near_max_decode(){run(r#"
fn expirations(c: &[u8])->int {
 let mut cnt=0
 for i in 0..8 {cnt=cnt | (i64(c[i]) << (i*8))}
 return cnt
}
fn main()->int {
 match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
  match std.os.timerfd_settime(tf,TimerWhen::Relative,1000000,1000000) {Err(e)=>return e,Ok(_)=>{}}
  match std.os.sleep_ms(10) {Err(e)=>return e,Ok(_)=>{}}
  let mut c:[u8;8]=[u8(0);8]
  match std.os.read_some(tf.value,&mut c,0,8) {Err(e)=>return e,Ok(n)=>assert(n==8 and expirations(&c)>=2)}
  match std.os.clock_gettime(Clock::Monotonic) {Err(e)=>return e,Ok(t)=>{
   let deadline=t.seconds*1000000000+t.nanoseconds+5000000
   match std.os.timerfd_settime(tf,TimerWhen::Absolute,deadline,0) {Err(e)=>return e,Ok(_)=>{}}
  }}
  match std.os.sleep_ms(20) {Err(e)=>return e,Ok(_)=>{}}
  match std.os.read_some(tf.value,&mut c,0,8) {Err(e)=>return e,Ok(n)=>assert(n==8 and expirations(&c)>=1)}
  match std.os.timerfd_settime(tf,TimerWhen::Relative,9223372036854775807,0) {Err(e)=>return e,Ok(_)=>{}}
  match std.os.timerfd_gettime(tf) {Err(e)=>return e,Ok(v)=>assert(v.remaining_ns>9000000000000000000 and v.interval_ns==0)}
  assert(std.os.timerfd_close(tf).unwrap_or(-1)==0)
 }}
 return 0
}
"#,"periodic_abs")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn timerfd_nonblocking_eagain_and_closed_fds(){run(r#"
fn main()->int {
 match std.os.timerfd_open_nonblocking(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
  match std.os.timerfd_settime(tf,TimerWhen::Relative,3600000000000,0) {Err(e)=>return e,Ok(_)=>{}}
  let mut c:[u8;8]=[u8(0);8]
  match std.os.read_some(tf.value,&mut c,0,8) {Err(e)=>assert(e == -11),_=>return 1}
  match std.os.timerfd_settime(tf,TimerWhen::Relative,-5,0) {Err(e)=>assert(e == -22),_=>return 2}
  match std.os.timerfd_settime(tf,TimerWhen::Absolute,-1,-1) {Err(e)=>assert(e == -22),_=>return 3}
  assert(std.os.timerfd_close(tf).unwrap_or(-1)==0)
  match std.os.timerfd_gettime(tf) {Err(e)=>assert(e == -9),_=>return 4}
 }}
 return 0
}
"#,"nonblocking")}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn epoll_event_record_decode_and_guards(){run(r#"
fn main()->int {
 let mut b:[u8;32]=[u8(0);32]
 b[0]=u8(5); b[4]=u8(42)
 match std.os.epoll_event_at(&b,1,0) {Err(e)=>return e,Ok(ev)=>{
  assert(ev.fd==42 and ev.mask==5)
  assert(std.os.epoll_event_is(ev,EpollEventKind::Read))
  assert(std.os.epoll_event_is(ev,EpollEventKind::Write))
  assert(not std.os.epoll_event_is(ev,EpollEventKind::Priority))
 }}
 let mut tiny:[u8;11]=[u8(0);11]
 match std.os.epoll_event_at(&tiny,0,0) {Err(e)=>assert(e == -22),_=>return 1}
 match std.os.epoll_event_at(&b,1,1) {Err(e)=>assert(e == -22),_=>return 2}
 let mut neg:[u8;16]=[u8(0);16]
 neg[4]=u8(255); neg[5]=u8(255); neg[6]=u8(255); neg[7]=u8(255)
 neg[8]=u8(255); neg[9]=u8(255); neg[10]=u8(255); neg[11]=u8(255)
 match std.os.epoll_event_at(&neg,1,0) {Err(e)=>assert(e == -5),_=>return 3}
 let mut short:[u8;20]=[u8(0);20]
 match std.os.epoll_event_at(&short,2,0) {Err(e)=>assert(e == -22),_=>return 4}
 return 0
}
"#,"decode")}
#[test]
fn epoll_timerfd_target_and_signature_contracts(){
 let pre="let ep=new Epoll {value:0}; let tf=new TimerFd {value:0}; let ev=new EpollEvent {fd:0,mask:0}; let interest=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}; let mut b:[u8;64]=[u8(0);64]; let mut b32:[u8;32]=[u8(0);32]; let mut m8:[u8;8]=[u8(0);8]; let blocked:[Signal;1]=[Signal::Interrupt]; ";
 for expr in ["std.os.epoll_open()","std.os.epoll_add(ep,0,interest)","std.os.epoll_modify(ep,0,interest)","std.os.epoll_remove(ep,0)","std.os.epoll_wait(ep,&mut b,0)","std.os.epoll_pwait(ep,&mut b,0,&blocked)","std.os.epoll_event_at(&b,1,0)","std.os.epoll_event_is(ev,EpollEventKind::Read)","std.os.epoll_close(ep)","std.os.timerfd_open(TimerClock::Monotonic)","std.os.timerfd_open_nonblocking(TimerClock::Realtime)","std.os.timerfd_settime(tf,TimerWhen::Relative,1,0)","std.os.timerfd_gettime(tf)","std.os.timerfd_close(tf)","linux_host_epoll_open(0)","linux_host_epoll_ctl(0,1,0,1)","linux_host_epoll_wait(0,&mut b,0)","linux_host_epoll_pwait(0,&mut b,0,&m8)","linux_host_timerfd_create(1,0)","linux_host_timerfd_settime(0,0,1,0)","linux_host_timerfd_gettime(0,&mut b32)"] {
  let src=format!("fn main()->int {{ {pre} let x={expr}; return 0 }}");
  compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{expr}: {e:?}"));
  for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,target).err().unwrap().code,"E0902","{expr} {target:?}");}
 }
 for expr in ["linux_host_epoll_ctl(0,1,0)","linux_host_epoll_wait(0,5,0)","linux_host_epoll_pwait(0,5,0,&m8)","linux_host_timerfd_create(1)","linux_host_timerfd_gettime(0,5)","std.os.epoll_add(ep,0,1)","std.os.timerfd_settime(tf,TimerWhen::Relative,1)"] {
  let src=format!("fn main()->int {{ {pre} let x={expr}; return 0 }}");
  assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");
 }
}
#[test]
fn epoll_timerfd_sir_gates_and_slice_provenance(){
 use golda::{ast::{SirExpr as E,SirStmt as S},stdlib::StdFn,sir_verify::{verify_program,verify_target}};
 let mut p=golda::compile_to_sir_with_tier("fn main()->int { return 0 }",OptTier::O0).unwrap();
 p.strings.push("x".into());let index=p.strings.len()-1;
 for (func,args) in [(StdFn::HostEpollOpen,vec![E::Int(0)]),(StdFn::HostTimerfdCreate,vec![E::Int(0),E::Int(0)])] {
  p.funcs[0].body=vec![S::Return(Some(E::StdCall{func,args}))];
  verify_program(&p).unwrap_or_else(|e|panic!("{func:?}: {e:?}"));
  verify_target(&p,TargetOs::LinuxX86_64).unwrap();
  for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {assert_eq!(verify_target(&p,target).unwrap_err().code,"E0902","{func:?} {target:?}");}
 }
 for func in [StdFn::HostEpollCtl,StdFn::HostTimerfdSettime] {
  p.funcs[0].body=vec![S::Return(Some(E::StdCall{func,args:vec![E::Int(0),E::Int(0),E::Int(0),E::Int(0)]}))];
  verify_program(&p).unwrap_or_else(|e|panic!("{func:?}: {e:?}"));
  verify_target(&p,TargetOs::LinuxX86_64).unwrap();
  for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {assert_eq!(verify_target(&p,target).unwrap_err().code,"E0902","{func:?} {target:?}");}
 }
 let forged=[(StdFn::HostEpollWait,vec![E::Int(0),E::StrId(index),E::Int(0)]),(StdFn::HostEpollPwait,vec![E::Int(0),E::StrId(index),E::Int(0),E::StrId(index)]),(StdFn::HostTimerfdGettime,vec![E::Int(0),E::StrId(index)])];
 for (func,args) in forged {
  p.funcs[0].body=vec![S::Return(Some(E::StdCall{func,args}))];
  assert_eq!(verify_program(&p).unwrap_err().code,"E0901","{func:?}");
 }
}
#[test]
fn epoll_timerfd_reject_irq_safe_calls(){
 for expr in ["linux_host_epoll_open(0)","linux_host_epoll_ctl(0,1,0,1)","linux_host_epoll_wait(0,&mut b,0)","linux_host_epoll_pwait(0,&mut b,0,&m8)","linux_host_timerfd_create(1,0)","linux_host_timerfd_settime(0,0,1,0)","linux_host_timerfd_gettime(0,&mut b32)"] {
  let src=format!("irq_safe fn f()->int {{ let mut b:[u8;64]=[u8(0);64]; let mut m8:[u8;8]=[u8(0);8]; let mut b32:[u8;32]=[u8(0);32]; let x={expr}; return 0 }}\nfn main()->int {{ return 0 }}");
  assert_eq!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).err().unwrap().code,"E0509","{expr}");
 }
}
#[test]
fn epoll_timerfd_catalog_and_constants(){
 use golda::stdlib::StdFn;
 let os=golda::std_catalog::find_module("os").unwrap();
 for name in ["epoll_open","epoll_add","epoll_modify","epoll_remove","epoll_wait","epoll_pwait","epoll_event_at","epoll_event_is","epoll_close","timerfd_open","timerfd_open_nonblocking","timerfd_settime","timerfd_gettime","timerfd_close"] {
  assert!(os.exported_fns.contains(&name),"missing std.os.{name}");
  assert!(golda::std_catalog::catalog_mangled_fn("os",name).is_some(),"missing resolver for std.os.{name}");
 }
 for name in ["Epoll","EpollInterest","EpollEvent","EpollEventKind","TimerFd","TimerClock","TimerWhen","TimerValue"] {assert!(os.exported_types.contains(&name),"missing std.os type {name}");}
 for name in ["EPOLL_CTL_ADD","EPOLL_CTL_DEL","EPOLL_CTL_MOD","EPOLL_CLOEXEC","TFD_CLOEXEC","TFD_NONBLOCK","TFD_TIMER_ABSTIME","TFD_TIMER_CANCEL_ON_SET"] {
  assert!(os.exported_consts.contains(&name),"missing std.os.{name}");
  assert!(golda::std_catalog::catalog_mangled_const("os",name).is_some(),"constant resolver cannot find std.os.{name}");
 }
 assert_eq!(StdFn::resolve(None,"linux_host_epoll_open"),Some(StdFn::HostEpollOpen));
 assert_eq!(StdFn::resolve(None,"linux_host_epoll_ctl"),Some(StdFn::HostEpollCtl));
 assert_eq!(StdFn::resolve(None,"linux_host_epoll_wait"),Some(StdFn::HostEpollWait));
 assert_eq!(StdFn::resolve(None,"linux_host_epoll_pwait"),Some(StdFn::HostEpollPwait));
 assert_eq!(StdFn::resolve(None,"linux_host_timerfd_create"),Some(StdFn::HostTimerfdCreate));
 assert_eq!(StdFn::resolve(None,"linux_host_timerfd_settime"),Some(StdFn::HostTimerfdSettime));
 assert_eq!(StdFn::resolve(None,"linux_host_timerfd_gettime"),Some(StdFn::HostTimerfdGettime));
 for func in [StdFn::HostEpollOpen,StdFn::HostEpollCtl,StdFn::HostEpollWait,StdFn::HostEpollPwait,StdFn::HostTimerfdCreate,StdFn::HostTimerfdSettime,StdFn::HostTimerfdGettime] {
  assert!(!func.is_pure(),"{func:?}");
  assert!(func.eval_comptime(&[]).is_none(),"{func:?}");
 }
 let src="fn main()->int { @comptime_assert(std.os.EPOLL_CTL_ADD==1); @comptime_assert(std.os.EPOLL_CTL_DEL==2); @comptime_assert(std.os.EPOLL_CTL_MOD==3); @comptime_assert(std.os.EPOLL_CLOEXEC==524288); @comptime_assert(std.os.TFD_CLOEXEC==524288); @comptime_assert(std.os.TFD_NONBLOCK==2048); @comptime_assert(std.os.TFD_TIMER_ABSTIME==1); @comptime_assert(std.os.TFD_TIMER_CANCEL_ON_SET==2); return 0 }";
 for tier in TIERS {compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn epoll_timerfd_eintr_retry_policies(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 match std.os.epoll_open() {Err(e)=>assert(e == -4),_=>return 1}
 match std.os.epoll_open() {Err(e)=>return e,Ok(ep)=>{
  match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>assert(e == -4),_=>return 2}
  match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
   let interest=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
   match std.os.timerfd_settime(tf,TimerWhen::Relative,500000000,0) {Err(e)=>assert(e == -4),_=>return 3}
   match std.os.timerfd_settime(tf,TimerWhen::Relative,500000000,0) {Err(e)=>return e,Ok(_)=>{}}
   match std.os.epoll_add(ep,tf.value,interest) {Err(e)=>assert(e == -4),_=>return 4}
   match std.os.epoll_add(ep,tf.value,interest) {Err(e)=>return e,Ok(_)=>{}}
   let mut out:[u8;64]=[u8(0);64]
   let blocked:[Signal;1]=[Signal::Interrupt]
   match std.os.epoll_pwait(ep,&mut out,0,&blocked) {Err(e)=>assert(e == -4),_=>return 5}
   match std.os.epoll_wait(ep,&mut out,500) {Err(e)=>assert(e == -4),_=>return 6}
   match std.os.timerfd_gettime(tf) {Err(e)=>return e+100,Ok(v)=>assert(v.remaining_ns>0 and v.remaining_ns<=500000000 and v.interval_ns==0)}
   match std.os.epoll_close(ep) {Err(e)=>assert(e == -4),_=>return 7}
   match std.os.epoll_close(ep) {Err(e)=>return e,Ok(_)=>{}}
   match std.os.timerfd_close(tf) {Err(e)=>return e,Ok(_)=>{}}
  }}
 }}
 return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-epoll-eintr-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_eintr_fault.py")).arg(&report).arg(&exe).output().unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  let stats=std::fs::read_to_string(&report).unwrap();
  assert!(stats.contains("\"calls\": {\"read\": 0, \"write\": 0, \"close\": 3, \"ppoll\": 0}"),"{stats}");
  assert!(stats.contains("\"injected\": {\"read\": 0, \"write\": 0, \"close\": 1, \"ppoll\": 0}"),"{stats}");
  assert!(stats.contains("\"extra_calls\": {\"epoll_wait\": 1, \"epoll_ctl\": 2, \"epoll_pwait\": 1, \"timerfd_create\": 2, \"timerfd_settime\": 2, \"timerfd_gettime\": 2, \"epoll_create1\": 2}"),"{stats}");
  assert!(stats.contains("\"extra_injected\": {\"epoll_wait\": 1, \"epoll_ctl\": 1, \"epoll_pwait\": 1, \"timerfd_create\": 1, \"timerfd_settime\": 1, \"timerfd_gettime\": 1, \"epoll_create1\": 1}"),"{stats}");
  let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);
 }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn epoll_timerfd_cloexec_is_kernel_state_and_cleared_on_exec(){
 use std::{io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,process::{Command,Stdio}};
 let src=r#"
fn append(dst:&mut [u8], used:int, src:&[u8])->int {
 let mut k=used
 for i in 0..len(src) {
  if k>=len(dst) { return -1 }
  dst[k]=src[i]; k=k+1
 }
 return k
}
fn append_fd(dst:&mut [u8], used:int, fd:int)->int {
 if fd<0 or fd>99 { return -1 }
 if fd>=10 {
  if used+2>len(dst) { return -1 }
  dst[used]=u8(48+fd/10); dst[used+1]=u8(48+fd%10); return used+2
 }
 if used+1>len(dst) { return -1 }
 dst[used]=u8(48+fd); return used+1
}
fn main()->int {
 match std.os.epoll_open() {Err(e)=>return e,Ok(ep)=>{
  match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
   print_int(ep.value); print(" "); print_int(tf.value); print("\n")
   let mut sync:[u8;1]=[u8(0)]
   assert(host_read(0,&mut sync,0,1)==1)
   let seg1:[u8;SEG1LEN]=[SEG1]
   let seg2:[u8;SEG2LEN]=[SEG2]
   let seg3:[u8;SEG3LEN]=[SEG3]
   let mut cmd:[u8;160]=[u8(0);160]
   let mut k=0
   k=append(&mut cmd,k,&seg1)
   k=append_fd(&mut cmd,k,ep.value)
   k=append(&mut cmd,k,&seg2)
   k=append_fd(&mut cmd,k,tf.value)
   k=append(&mut cmd,k,&seg3)
   if k<0 { return -1 }
   let path:[u8;7]=[u8(47),u8(98),u8(105),u8(110),u8(47),u8(115),u8(104)]
   let a0:[u8;2]=[u8(115),u8(104)]
   let flag:[u8;2]=[u8(45),u8(99)]
   let mut argv:[u8;128]=[u8(0);128]
   let p1=std.os.argv_append(&mut argv,0,&a0).unwrap_or(-1)
   let p2=std.os.argv_append(&mut argv,p1,&flag).unwrap_or(-1)
   let cmdview:&[u8]=&cmd
   let p3=std.os.argv_append(&mut argv,p2,cmdview.slice(0,k)).unwrap_or(-1)
   let view:&[u8]=&argv
   match std.os.run(&path,view.slice(0,p3),0,1,2) {
    Ok(status)=>match status {
     ProcessStatus::Exited(code)=>assert(code==0),
     ProcessStatus::Signaled(_)=>return 1,
    },
    Err(error)=>return error,
   }
  }}
 }}
 return 0
}
"#.replace("SEG1LEN","24").replace("SEG1","u8(116),u8(101),u8(115),u8(116),u8(32),u8(33),u8(32),u8(45),u8(101),u8(32),u8(47),u8(112),u8(114),u8(111),u8(99),u8(47),u8(115),u8(101),u8(108),u8(102),u8(47),u8(102),u8(100),u8(47)").replace("SEG2LEN","28").replace("SEG2","u8(32),u8(38),u8(38),u8(32),u8(116),u8(101),u8(115),u8(116),u8(32),u8(33),u8(32),u8(45),u8(101),u8(32),u8(47),u8(112),u8(114),u8(111),u8(99),u8(47),u8(115),u8(101),u8(108),u8(102),u8(47),u8(102),u8(100),u8(47)").replace("SEG3LEN","24").replace("SEG3","u8(32),u8(38),u8(38),u8(32),u8(101),u8(99),u8(104),u8(111),u8(32),u8(67),u8(76),u8(79),u8(69),u8(88),u8(69),u8(67),u8(95),u8(69),u8(88),u8(69),u8(67),u8(95),u8(79),u8(75)");
 for tier in TIERS {
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-epoll-cloexec-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();
  let mut stdout=BufReader::new(child.stdout.take().unwrap());
  let mut line=String::new();stdout.read_line(&mut line).unwrap();
  let fds:Vec<u32>=line.split_whitespace().map(|v|v.parse().unwrap()).collect();
  assert_eq!(fds.len(),2,"{tier:?}: {line}");
  for fd in &fds {
   let info=std::fs::read_to_string(format!("/proc/{}/fdinfo/{fd}",child.id())).unwrap();
   let flags=u32::from_str_radix(info.lines().find_map(|l|l.strip_prefix("flags:\t")).unwrap(),8).unwrap();
   assert_ne!(flags & 0o2000000,0,"{tier:?}: fd {fd} lacks kernel FD_CLOEXEC: {info}");
  }
  child.stdin.take().unwrap().write_all(b"x").unwrap();
  let mut rest=String::new();stdout.read_line(&mut rest).unwrap();
  assert_eq!(rest.trim(),"CLOEXEC_EXEC_OK","{tier:?}: fds survived exec without CLOEXEC");
  let out=child.wait_with_output().unwrap();
  assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  let _=std::fs::remove_file(&exe);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn external_write_buffers_survive_all_optimization_tiers(){run(r#"
fn main()->int {
 match std.os.eventfd_open(EventFdMode::Counter,u32(0)) {Err(e)=>return e,Ok(ef)=>{
  match std.os.epoll_open() {Err(e)=>return e,Ok(ep)=>{
   let interest=new EpollInterest {read:true,write:false,priority:false,rdhup:false,edge:false,oneshot:false}
   match std.os.epoll_add(ep,ef.value,interest) {Err(e)=>return e,Ok(_)=>{}}
   match std.os.eventfd_write(ef,u64(1)) {Err(e)=>return e,Ok(_)=>{}}
   let mut out:[u8;64]=[u8(170);64]
   match std.os.epoll_wait(ep,&mut out,1000) {Err(e)=>return e,Ok(n)=>{
    assert(n==1)
    assert(out[0]==1 and out[1]==0 and out[2]==0 and out[3]==0)
    assert(out[4]==u8(ef.value) and out[5]==0 and out[6]==0 and out[7]==0)
    assert(out[8]==0 and out[9]==0 and out[10]==0 and out[11]==0)
    assert(out[12]==170 and out[63]==170)
   }}
   assert(std.os.epoll_close(ep).unwrap_or(-1)==0)
   assert(std.os.eventfd_close(ef).unwrap_or(-1)==0)
  }}
  match std.os.timerfd_open(TimerClock::Monotonic) {Err(e)=>return e,Ok(tf)=>{
   let mut g:[u8;32]=[u8(170);32]
   assert(linux_host_timerfd_gettime(tf.value,&mut g)==32)
   assert(g[0]==0 and g[7]==0 and g[16]==0 and g[23]==0 and g[31]==0)
   assert(std.os.timerfd_close(tf).unwrap_or(-1)==0)
  }}
 }}
 return 0
}
"#,"external_write")}

#[path = "support/spawn.rs"]
mod spawn;
