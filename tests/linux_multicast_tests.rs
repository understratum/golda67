#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_join_and_leave_on_loopback_ipv4_ipv6(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let index:u32=std::fs::read_to_string("/sys/class/net/lo/ifindex").unwrap().trim().parse().unwrap();
 for family in [4,6] {for tier in TIERS {
 let (open,call)=if family==4 {("std.os.socket_open(SocketKind::Datagram)","std.os.socket_multicast_ipv4(s,u32(0xef010203),u32(0x7f000001),ACTION)".to_string())}else{("std.os.socket_open_ipv6(SocketKind::Datagram)",format!("std.os.socket_multicast_ipv6(s,new Ipv6Endpoint {{high:-72057594037927936,low:258,port:u16(0),scope_id:u32({index})}},ACTION)"))};
 let interface = if family==4 {"2130706433".to_owned()} else {index.to_string()};
 let join=call.replace("ACTION","MulticastAction::Join");let leave=call.replace("ACTION","MulticastAction::Leave");let src=format!(r#"
fn main()->int {{
 assert(linux_host_socket_multicast(-1,0,0,0,0)==-22)
 assert(linux_host_socket_multicast(0,0,1,0,0)==-22)
 assert(linux_host_socket_multicast(0,0,0,0,2)==-22)
 assert(linux_host_socket_multicast(0,0,0,0,4)==-22)
 match {open} {{Err(e)=>return e,Ok(s)=>{{
 assert(std.os.socket_multicast_interface_ipv{family}(s,u32(INTERFACE)).unwrap_or(-1)==0)
 assert(std.os.socket_ip_option(s,SocketIpOption::UnicastHops,64).unwrap_or(-1)==0)
 assert(std.os.socket_ip_option(s,SocketIpOption::MulticastHops,3).unwrap_or(-1)==0)
 assert(std.os.socket_ip_option(s,SocketIpOption::MulticastLoop,1).unwrap_or(-1)==0)
 match std.os.socket_ip_option(s,SocketIpOption::MulticastLoop,2) {{Err(e)=>assert(e == -22),_=>return 2}}
 assert({join}.unwrap_or(-1)==0)
 assert({leave}.unwrap_or(-1)==0)
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#).replace("INTERFACE",&interface);
 let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("IPv{family} {tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-mcast-{family}-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"IPv{family} {tier:?}: {}",String::from_utf8_lossy(&out.stderr));
 }}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn ipv4_multicast_datagram_is_delivered_to_loopback_membership(){
 use std::{net::{Ipv4Addr,UdpSocket},os::unix::fs::PermissionsExt,process::Command,time::Duration};
 for tier in TIERS {
  let receiver=UdpSocket::bind("0.0.0.0:0").unwrap();receiver.join_multicast_v4(&Ipv4Addr::new(239,1,2,3),&Ipv4Addr::LOCALHOST).unwrap();receiver.set_read_timeout(Some(Duration::from_secs(4))).unwrap();let port=receiver.local_addr().unwrap().port();
  let src=format!(r#"
fn main()->int {{
 match std.os.socket_open(SocketKind::Datagram) {{Err(e)=>return e,Ok(s)=>{{
 assert(std.os.socket_multicast_interface_ipv4(s,u32(0x7f000001)).unwrap_or(-1)==0)
 assert(std.os.socket_ip_option(s,SocketIpOption::MulticastLoop,1).unwrap_or(-1)==0)
 let a=new Ipv4Endpoint {{address:u32(0xef010203),port:u16({port})}}
 let b:[u8;2]=[u8(71),u8(76)]
 assert(std.os.socket_send_to_ipv4(s,&b,0,2,a).unwrap_or(-1)==2)
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-mcast-send-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let mut b=[0;8];let(n,_)=receiver.recv_from(&mut b).unwrap();assert_eq!(&b[..n],b"GL");
 }
}

#[path = "support/spawn.rs"]
mod spawn;
