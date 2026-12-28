#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn hosts_parser_handles_aliases_families_comments_and_case_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let config=b"# comment\n192.0.2.1 example.test Alias\tALIAS2 # other.example\n::1 EXAMPLE.test ipv6-only\r\nwrong.invalid bogus\n192.0.2.2 other.example\n";
 let data=config.iter().map(|c|format!("u8({c})")).collect::<Vec<_>>().join(",");
 let src=format!(r#"
fn main()->int {{
 let data:[u8;{}]=[{}]
 let name:[u8;6]=[u8(97),u8(108),u8(73),u8(97),u8(115),u8(46)]
 match std.os.hosts_lookup_ipv4(&data,&name) {{Err(e)=>return e,Ok(a)=>assert(a==u32(3221225985))}}
 match std.os.hosts_lookup_ipv6(&data,&name) {{Err(e)=>assert(e == -2),_=>return 1}}
 let v6:[u8;12]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(116),u8(101),u8(115),u8(116)]
 match std.os.hosts_lookup_ipv6(&data,&v6) {{Err(e)=>return e,Ok(a)=>assert(a.high==0 and a.low==1)}}
 let hidden:[u8;13]=[u8(111),u8(116),u8(104),u8(101),u8(114),u8(46),u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101)]
 match std.os.hosts_lookup_ipv4(&data,&hidden) {{Err(e)=>return e,Ok(a)=>assert(a==u32(3221225986))}}
 return 0
}}"#,config.len(),data);
 for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-hosts-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn system_resolution_uses_numeric_literals_and_local_hosts_before_dns() {
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let hosts=std::fs::read_to_string("/etc/hosts").unwrap_or_default();
 let expected=if hosts.len()<=16384 {hosts.lines().filter_map(|line|{let mut fields=line.split('#').next()?.split_whitespace();let addr=fields.next()?.parse::<std::net::Ipv4Addr>().ok()?;if fields.any(|x|x.eq_ignore_ascii_case("localhost")){Some(u32::from(addr))}else{None}}).next()} else {None};
 let local=expected.map_or(String::new(),|v|format!(r#"
 let host:[u8;9]=[u8(108),u8(111),u8(99),u8(97),u8(108),u8(104),u8(111),u8(115),u8(116)]
 match std.os.resolve_system_ipv4(&host,1000) {{Err(e)=>return e,Ok(a)=>assert(a==u32({v}))}}
 "#));
 let src=format!(r#"fn main()->int {{
 let v4:[u8;9]=[u8(49),u8(50),u8(55),u8(46),u8(48),u8(46),u8(48),u8(46),u8(49)]
 let v6:[u8;3]=[u8(58),u8(58),u8(49)]
 match std.os.resolve_system_ipv4(&v4,1000) {{Err(e)=>return e,Ok(a)=>assert(a==u32(2130706433))}}
 match std.os.resolve_system_ipv6(&v6,1000) {{Err(e)=>return e,Ok(a)=>assert(a.high==0 and a.low==1)}}
 match std.os.resolve_system_ipv4(&v4,0) {{Err(e)=>assert(e == -22),_=>return 1}}
 {local}
 return 0
}}"#);
 for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-hosts-system-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));}
}
#[test]
fn hosts_and_system_resolution_are_linux_x86_sealed(){
 let setup="let a:[u8;1]=[u8(97)]\n";
 for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
  let src=format!("fn main()->int {{{setup} let r=std.os.hosts_lookup_ipv4(&a,&a)\nreturn 0}}");
  let result=golda::compile_source_with_options(&src,target,golda::cpu::CpuFeatures::baseline(),OptTier::O0,None);
  if target==TargetOs::LinuxX86_64 {result.unwrap();} else {assert_eq!(result.err().unwrap().code,"E0902");}
  if target!=TargetOs::LinuxX86_64 {let src=format!("fn main()->int {{{setup} let r=std.os.resolve_system_ipv6(&a,100)\nreturn 0}}");let err=golda::compile_source_with_options(&src,target,golda::cpu::CpuFeatures::baseline(),OptTier::O0,None).err().unwrap();assert_eq!(err.code,"E0902","{target:?}: {err:?}");}
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn hosts_file_read_and_close_faults_preserve_error_precedence(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn check(expected:int) {
 let name:[u8;4]=[u8(116),u8(101),u8(115),u8(116)]
 match std.os.resolve_system_ipv4(&name,100) {Err(e)=>assert(e==expected),_=>assert(false)}
}
fn main()->int {
check(-7)
check(-5)
check(-4)
return 0
}"#;
 for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {let art=golda::compile_source_with_options(src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-hosts-fault-{}-{tier:?}",std::process::id()));let report=std::env::temp_dir().join(format!("golda-hosts-fault-{}-{tier:?}.json",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=Command::new("python3").arg("tests/support/linux_hosts_read_fault.py").arg(&report).arg(&exe).output().unwrap();let json=std::fs::read_to_string(&report).unwrap_or_default();let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);assert!(out.status.success(),"{tier:?}: {json} {}",String::from_utf8_lossy(&out.stderr));assert!(json.contains("\"reads\": 3") && json.contains("\"closes\": 3") && json.contains("\"connects\": 0"),"{tier:?}: {json}");}
}

#[path = "support/spawn.rs"]
mod spawn;
