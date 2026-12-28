#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
#[test]
fn ipv4_and_ipv6_vectors_match_rust_reference(){
 use std::{net::{Ipv4Addr,Ipv6Addr},str::FromStr};
 let good4=["0.0.0.0","127.0.0.1","192.0.2.128","255.255.255.255"];
 let good6=["::","::1","2001:db8:85a3::8a2e:370:7334","2001:DB8:0:0:0:0:192.0.2.128","::ffff:192.0.2.128","ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff","fe80::1234"];
 let bad4=["","1.2.3","01.2.3.4","256.0.0.1","1.2.3.4.5","1.2.3.-4","127.1"," 127.0.0.1"];
 let bad6=["","1",":::1","1:",":1","1::2::3","1:2:3:4:5:6:7:8:9","1:2:3:4:5:6:7","10000::1","::ffff:192.00.2.1","fe80::1%lo","[::1]","1:2:3:4:5:6:7:8::"];

 let cases:Vec<_>=good4.iter().map(|v|(*v,false,true)).chain(good6.iter().map(|v|(*v,true,true))).chain(bad4.iter().map(|v|(*v,false,false))).chain(bad6.iter().map(|v|(*v,true,false))).collect();
 for group in cases.chunks(4) {
  let mut src=String::from("fn main()->int {\n");
  for (idx,(address,v6,good)) in group.iter().copied().enumerate() {
   let len=address.len().max(1);let bytes=if address.is_empty(){"u8(0)".to_owned()}else{address.bytes().map(|x|format!("u8({x})")).collect::<Vec<_>>().join(",")};
   src+=&format!("let a{idx}:[u8;{len}]=[{bytes}]\nlet s{idx}:&[u8]=&a{idx}\n");let expr=format!("std.os.ipv{}_parse(s{idx}.slice(0,{}))",if v6{6}else{4},address.len());
   if !good {src+=&format!("match {expr} {{Err(e)=>assert(e == -22),_=>return 1}}\n");} else if v6 {
    let v=Ipv6Addr::from_str(address).unwrap().octets();let high=i64::from_be_bytes(v[..8].try_into().unwrap());let low=i64::from_be_bytes(v[8..].try_into().unwrap());src+=&format!("match {expr} {{Err(e)=>return e,Ok(a)=>assert(a.high=={high} and a.low=={low})}}\n");
   } else {let n=u32::from(Ipv4Addr::from_str(address).unwrap());src+=&format!("match {expr} {{Err(e)=>return e,Ok(a)=>assert(a==u32({n}))}}\n");}
  }
  src+="return 0\n}\n";
  for tier in TIERS {let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?} {group:?}: {e:?}"));
   #[cfg(all(target_os="linux",target_arch="x86_64"))] {use std::{os::unix::fs::PermissionsExt,process::Command};let exe=std::env::temp_dir().join(format!("golda-ip-parse-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"{tier:?} {group:?}: {}",String::from_utf8_lossy(&out.stderr));}
  }
 }

}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn format_ip_and_check_no_write_on_short_buffer() {
 use std::{net::{Ipv4Addr,Ipv6Addr},os::unix::fs::PermissionsExt,process::Command,str::FromStr};
 for tier in TIERS { for n in [0i64,1,-1,0x010a63ff,0x64fa0100,2306139570357600256] {for v6 in [false,true] {
 let expr=if v6 {format!("std.os.ipv6_format(new Ipv6Address {{high:{n},low:1234605616436508552}},") }else{format!("std.os.ipv4_format(u32({}),",n as u32)};
 let src=format!(r#"fn main()->int {{
 let mut out:[u8;40]=[u8(88);40]
 let s:&mut [u8]=&mut out
 match {expr} s.slice(0,1)) {{ Err(e)=>assert(e == -28),_=>return 1 }}
 for i in 0..40 {{assert(s[i]==88)}}
 let used={expr} s).unwrap_or(-1)
 assert(used>0 and used<40 and s[used]==88)
 let mut out2:[u8;40]=[u8(88);40]
 let t:&mut [u8]=&mut out2
 match {expr} t.slice(0,used)) {{Err(e)=>return e,Ok(n)=>assert(n==used)}}
 for i in 0..used {{assert(t[i]==s[i])}}
 for i in 0..40 {{t[i]=u8(88)}}
 match {expr} t.slice(0,used-1)) {{Err(e)=>assert(e == -28),_=>return 1}}
 for i in 0..40 {{assert(t[i]==88)}}
 assert(host_write(1,s,0,used)==used)
 return 0
}}"#);
 let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?} {v6}: {e:?}"));let path=std::env::temp_dir().join(format!("golda-format-{}-{tier:?}",std::process::id()));std::fs::write(&path,art.bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=std::fs::remove_file(path);assert!(out.status.success(),"{tier:?} {v6}: {}",String::from_utf8_lossy(&out.stderr));let text=String::from_utf8(out.stdout).unwrap();if v6 {let a=Ipv6Addr::from_str(&text).unwrap();let mut expected=[0u8;16];expected[..8].copy_from_slice(&n.to_be_bytes());expected[8..].copy_from_slice(&1234605616436508552i64.to_be_bytes());assert_eq!(a.octets(),expected);assert_eq!(text,a.segments().iter().map(|s|format!("{s:x}")).collect::<Vec<_>>().join(":"));}else{assert_eq!(u32::from(Ipv4Addr::from_str(&text).unwrap_or_else(|_|panic!("{tier:?}: {text:?}"))),n as u32);assert_eq!(text,Ipv4Addr::from(n as u32).to_string());}
 }}}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn format_many_values_matches_independent_rust_text_all_tiers() {
 use std::{net::{Ipv4Addr,Ipv6Addr},os::unix::fs::PermissionsExt,process::Command};
 let mut state=0x243f6a8885a308d3u64;let mut values=Vec::new();for _ in 0..32 {state=state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);values.push(state as i64);}
 let vals=values.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
 let src=format!(r#"fn display(value:int) {{
  let mut buffer:[u8;40]=[u8(0);40]
  let b:&mut [u8]=&mut buffer
  let count=std.os.ipv4_format(u32(value),b).unwrap_or(-1)
  assert(count>0 and host_write(1,b,0,count)==count)
  print("\n")
  let address=new Ipv6Address {{high:value,low:-81985529216486896}}
  let n=std.os.ipv6_format(address,b).unwrap_or(-1)
  assert(n>0 and host_write(1,b,0,n)==n)
  print("\n")
}}
fn main()->int {{
 let values:[int;32]=[{vals}]
 for i in 0..32 {{display(values[i])}}
 return 0
}}"#);
 for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-format-many-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let text=String::from_utf8(out.stdout).unwrap();let lines=text.lines().collect::<Vec<_>>();assert_eq!(lines.len(),64,"{tier:?}");for (i,&value) in values.iter().enumerate(){assert_eq!(lines[2*i],Ipv4Addr::from(value as u32).to_string(),"{tier:?} {i}");let mut addr=[0u8;16];addr[..8].copy_from_slice(&value.to_be_bytes());addr[8..].copy_from_slice(&(-81985529216486896i64).to_be_bytes());let expected=Ipv6Addr::from(addr).segments().iter().map(|s|format!("{s:x}")).collect::<Vec<_>>().join(":");assert_eq!(lines[2*i+1],expected,"{tier:?} {i}");}}
}

#[path = "support/spawn.rs"]
mod spawn;
