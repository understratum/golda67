#![forbid(unsafe_code)]
#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
use golda::ast::{OptTier,TargetOs};
use std::{net::UdpSocket,os::unix::fs::PermissionsExt,process::Command,thread,time::Duration};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
// SIGCHLD from other concurrently running subprocess-based tests may
// interrupt a mock resolver socket. Retry only EINTR; propagate timeouts and
// other errors rather than making a spurious DNS implementation failure.
// Repeated signals may extend the socket's per-receive timeout.
fn retry_interrupted<T>(mut op:impl FnMut()->std::io::Result<T>)->std::io::Result<T> {
 loop {match op() {Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>continue,result=>return result}}
}
fn recv_retry(socket:&UdpSocket,buf:&mut [u8])->std::io::Result<(usize,std::net::SocketAddr)> {
 retry_interrupted(||socket.recv_from(buf))
}
#[test]
fn mock_resolver_retries_only_interrupted_receives() {
 let mut attempts=0;
 let value=retry_interrupted(|| {attempts+=1;if attempts<3 {Err(std::io::ErrorKind::Interrupted.into())} else {Ok(17)}}).unwrap();
 assert_eq!(value,17);assert_eq!(attempts,3);
 let mut attempts=0;
 let err=retry_interrupted(|| -> std::io::Result<()> {attempts+=1;Err(std::io::ErrorKind::WouldBlock.into())}).unwrap_err();
 assert_eq!(err.kind(),std::io::ErrorKind::WouldBlock);assert_eq!(attempts,1);
}
fn run(src:&str,tier:OptTier,tag:&str)->std::process::Output {
 let art=golda::compile_source_with_options(src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?} {tag}: {e:?}"));
 let exe=std::env::temp_dir().join(format!("golda-dns-{}-{tier:?}-{tag}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let output=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);output
}
fn answer(question:&[u8],qtype:u8)->Vec<u8>{let mut r=question.to_vec();r[2]=0x81;r[3]=0x80;r[7]=1;r.extend_from_slice(&[0xc0,0x0c,0,qtype,0,1,0,0,0,60,0,if qtype==28{16}else{4}]);if qtype==28 {r.extend_from_slice(&[0x20,1,0x0d,0xb8,0,0,0,0,0,0,0,0,0,0,0,1]);}else{r.extend_from_slice(&[192,0,2,4]);}r}
#[test]
fn four_family_combinations_work_all_tiers() {
 for tier in TIERS { for transport6 in [false,true] {for query6 in [false,true] {
  let server=UdpSocket::bind(if transport6{"[::1]:0"}else{"127.0.0.1:0"}).unwrap();server.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let port=server.local_addr().unwrap().port();
  let handler=thread::spawn(move||{let mut buf=[0u8;512];let (n,peer)=recv_retry(&server,&mut buf).unwrap();let qtype=if query6{28}else{1};assert_eq!(&buf[n-4..n],&[0,qtype,0,1]);server.send_to(&answer(&buf[..n],qtype),peer).unwrap();});
  let endpoint=if transport6 {format!("new Ipv6Endpoint {{high:0,low:1,port:u16({port}),scope_id:u32(0)}}")}else{format!("new Ipv4Endpoint {{address:u32(2130706433),port:u16({port})}}")};
  let func=match (query6,transport6) {(false,false)=>"dns_lookup_ipv4",(false,true)=>"dns_lookup_ipv4_via_ipv6",(true,false)=>"dns_lookup_ipv6_via_ipv4",(true,true)=>"dns_lookup_ipv6"};
  let check=if query6 {"assert(a.high==2306139568115548160 and a.low==1)"}else{"assert(a==u32(3221225988))"};
  let src=format!("fn main()->int {{let name:[u8;12]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109),u8(46)]\n match std.os.{func}({endpoint},&name,1000) {{Err(e)=>return e,Ok(a)=>{check}}}\nreturn 0}} ");
  let out=run(&src,tier,&format!("{transport6}-{query6}"));assert_eq!(out.status.code(),Some(0),"{tier:?} transport6={transport6} query6={query6}: {}",String::from_utf8_lossy(&out.stderr));handler.join().unwrap();
 }}}
}
#[test]
fn hostile_replies_cname_and_timeout_all_tiers() {
 for tier in TIERS {
  let server=UdpSocket::bind("127.0.0.1:0").unwrap();server.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let port=server.local_addr().unwrap().port();
  let handler=thread::spawn(move||{
   let mut b=[0u8;512];
   for case in 0..11 {let(n,peer)=recv_retry(&server,&mut b).unwrap();let mut r=answer(&b[..n],1);
    match case {
     0=>r[0]^=1,
     1=>{r[13]^=1;r[3]=0x83;},
     2=>{r[3]=0x83;},
     3=>{r[3]=0x82;},
     4=>{r[3]=0x85;},
     5=>{r[2]|=2;r[13]^=1;},
     6=>{r.pop();},
     7=>{r[n]=0xc0;r[n+1]=20;},
     8=>{r[n]=0xc0 | ((n>>8) as u8);r[n+1]=n as u8;},
     9=>{r.truncate(n);r[2]=0x81;r[3]=0x80;r[7]=1;r.extend_from_slice(&[0xc0,0x0c,0,5,0,1,0,0,0,60,0,8,5,b'a',b'l',b'i',b'a',b's',0xc0,0x0c]);},
     10=>{}, _=>unreachable!()
    }
    if case!=10 {server.send_to(&r,peer).unwrap();}
    if case==9 {let(n2,peer2)=recv_retry(&server,&mut b).unwrap();assert_eq!(&b[12..18],b"\x05alias");server.send_to(&answer(&b[..n2],1),peer2).unwrap();}
   }
  });
  let src=format!(r#"
fn check(server: Ipv4Endpoint, wanted: int) {{
 let name:[u8;11]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109)]
 match std.os.dns_lookup_ipv4(server,&name,100) {{Err(e)=>assert(e==wanted),Ok(a)=>{{assert(wanted==0 and a==u32(3221225988))}}}}
}}
fn main()->int {{
 let server=new Ipv4Endpoint {{address:u32(2130706433),port:u16({port})}}
 check(server,-71)
 check(server,-71)
 check(server,-2)
 check(server,-11)
 check(server,-13)
 check(server,-71)
 check(server,-71)
 check(server,-2)
 check(server,-71)
 check(server,0)
 check(server,-11)
 return 0
}}
"#);
  let out=run(&src,tier,"bad");assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));handler.join().unwrap();
 }
}
#[test]
fn truncated_udp_retries_over_framed_tcp_all_tiers() {
 use std::{io::{Read,Write},net::TcpListener};
 for tier in TIERS {for ipv6 in [false,true] {
  let udp=UdpSocket::bind(if ipv6{"[::1]:0"}else{"127.0.0.1:0"}).unwrap();let addr=udp.local_addr().unwrap();udp.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let tcp=TcpListener::bind(addr).unwrap();let port=addr.port();
  let server=thread::spawn(move||{
   let mut q=[0u8;512];let(n,peer)=recv_retry(&udp,&mut q).unwrap();let mut truncated=q[..n].to_vec();truncated[2]=0x83;truncated[3]=0x80;udp.send_to(&truncated,peer).unwrap();
   let(mut stream,_)=tcp.accept().unwrap();stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();let mut prefix=[0u8;2];stream.read_exact(&mut prefix).unwrap();let len=u16::from_be_bytes(prefix) as usize;let mut query=vec![0;len];stream.read_exact(&mut query).unwrap();assert_eq!(query,&q[..n]);
   let typ=if ipv6{28}else{1};let direct=answer(&query,typ);let mut reply=query.clone();reply[2]=0x81;reply[3]=0x80;reply[7]=2;reply.extend_from_slice(&[0xc0,0x0c,0,16,0,1,0,0,0,30,2,88]);reply.extend_from_slice(&[0;600]);reply.extend_from_slice(&direct[n..]);let len=(reply.len() as u16).to_be_bytes();stream.write_all(&len[..1]).unwrap();stream.write_all(&len[1..]).unwrap();for chunk in reply.chunks(37) {stream.write_all(chunk).unwrap();}
  });
  let endpoint=if ipv6 {format!("new Ipv6Endpoint {{high:0,low:1,port:u16({port}),scope_id:u32(0)}}")}else{format!("new Ipv4Endpoint {{address:u32(2130706433),port:u16({port})}}")};let call=if ipv6 {format!("match std.os.dns_lookup_ipv6({endpoint},&name,2000) {{Err(e)=>return e,Ok(a)=>assert(a.high==2306139568115548160 and a.low==1)}}")}else{format!("match std.os.dns_lookup_ipv4({endpoint},&name,2000) {{Err(e)=>return e,Ok(a)=>assert(a==u32(3221225988))}}")};
  let src=format!("fn main()->int {{let name:[u8;11]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109)]\n{call}\nreturn 0}}");let out=run(&src,tier,&format!("tcp-{ipv6}"));assert_eq!(out.status.code(),Some(0),"{tier:?} ipv6={ipv6}: {}",String::from_utf8_lossy(&out.stderr));server.join().unwrap();
 }}
}

#[test]
fn cname_loop_is_bounded_and_invalid_input_does_not_leak_fds() {
 use std::{io::{BufRead,BufReader,Write},process::Stdio};
 for tier in TIERS {
  let server=UdpSocket::bind("127.0.0.1:0").unwrap();server.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let port=server.local_addr().unwrap().port();
  let handler=thread::spawn(move||{let mut b=[0;512];for _ in 0..9 {let(n,peer)=recv_retry(&server,&mut b).unwrap();let mut r=b[..n].to_vec();r[2]=0x81;r[3]=0x80;r[7]=1;r.extend_from_slice(&[0xc0,0x0c,0,5,0,1,0,0,0,60,0,2,0xc0,0x0c]);server.send_to(&r,peer).unwrap();}});
  let src=format!(r#"fn main()->int {{
 let server=new Ipv4Endpoint {{address:u32(2130706433),port:u16({port})}}
 let name:[u8;11]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109)]
 match std.os.dns_lookup_ipv4(server,&name,1000) {{Err(e)=>assert(e == -40),_=>return 1}}
 let view:&[u8]=&name
 let mut i=0
 while i<128 {{
  match std.os.dns_lookup_ipv4(server,view.slice(0,0),1000) {{Err(e)=>assert(e == -22),_=>return 1}}
  match std.os.dns_lookup_ipv4(server,&name,0) {{Err(e)=>assert(e == -22),_=>return 1}}
  i=i+1
 }}
 print("ready\n")
 let mut b:[u8;1]=[u8(0)]
 assert(host_read(0,&mut b,0,1)==1)
 return 0
}}"#);
  let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-dns-fds-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();let mut line=String::new();BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();assert_eq!(line,"ready\n");handler.join().unwrap();let fds=std::fs::read_dir(format!("/proc/{}/fd",child.id())).unwrap().map(|x|std::fs::read_link(x.unwrap().path()).unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();assert!(!fds.iter().any(|x|x.starts_with("socket:") || x == "/dev/urandom"),"{tier:?} leaked descriptors: {fds:?}");child.stdin.take().unwrap().write_all(b"x").unwrap();assert!(child.wait().unwrap().success());let _=std::fs::remove_file(exe);
 }
}
#[test]
fn tcp_fallback_rejects_oversize_short_and_wrong_id() {
 use std::{io::{Read,Write},net::TcpListener};
 for tier in TIERS {
  let udp=UdpSocket::bind("127.0.0.1:0").unwrap();let addr=udp.local_addr().unwrap();udp.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let tcp=TcpListener::bind(addr).unwrap();let port=addr.port();
  let server=thread::spawn(move||{let mut b=[0;512];for case in 0..3 {let(n,peer)=recv_retry(&udp,&mut b).unwrap();let mut r=b[..n].to_vec();r[2]=0x83;r[3]=0x80;udp.send_to(&r,peer).unwrap();let(mut stream,_)=tcp.accept().unwrap();let mut prefix=[0;2];stream.read_exact(&mut prefix).unwrap();let mut q=vec![0;u16::from_be_bytes(prefix) as usize];stream.read_exact(&mut q).unwrap();match case {0=>stream.write_all(&4097u16.to_be_bytes()).unwrap(),1=>{stream.write_all(&100u16.to_be_bytes()).unwrap();stream.write_all(&[0;8]).unwrap();},_=>{let mut answer=answer(&q,1);answer[0]^=1;stream.write_all(&(answer.len() as u16).to_be_bytes()).unwrap();stream.write_all(&answer).unwrap();}}}});
  let src=format!(r#"fn check(server: Ipv4Endpoint, expected:int) {{let name:[u8;11]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109)]
 match std.os.dns_lookup_ipv4(server,&name,1000) {{Err(e)=>assert(e==expected),_=>assert(false)}} }}
 fn main()->int {{let server=new Ipv4Endpoint {{address:u32(2130706433),port:u16({port})}}
 check(server,-90)\ncheck(server,-71)\ncheck(server,-71)\nreturn 0}}"#).replace("\\ncheck","\ncheck").replace("\\nreturn","\nreturn");
  let out=run(&src,tier,"tcp-bad");assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));server.join().unwrap();
 }
}

#[test]
fn malformed_dns_records_are_rejected_in_many_packet_shapes() {
 for tier in TIERS {
  let server=UdpSocket::bind("127.0.0.1:0").unwrap();let port=server.local_addr().unwrap().port();server.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
  let worker=thread::spawn(move||{let mut b=[0;512];let mut state=123456789u32;for i in 0..100 {let(n,peer)=recv_retry(&server,&mut b).unwrap();state^=state<<13;state^=state>>17;state^=state<<5;let mut r=answer(&b[..n],1);match i%10 {
   0=>r.truncate((state as usize)%n),
   1=>r[0]^=1,
   2=>r[2]&=0x7f,
   3=>r[13]^=1,
   4=>r[5]=0,
   5=>{r[n]=0xc0|((n>>8)as u8);r[n+1]=n as u8;},
   6=>r[n]=64,
   7=>{r[n+10]=0xff;r[n+11]=0xff;},
   8=>{r[n+10]=0;r[n+11]=3;},
   _=>{r.resize(512,0);r[0]^=1;},
  };server.send_to(&r,peer).unwrap();}});
  let src=format!(r#"fn main()->int {{
 let server=new Ipv4Endpoint {{address:u32(2130706433),port:u16({port})}}
 let name:[u8;11]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109)]
 let mut i=0
 while i<100 {{match std.os.dns_lookup_ipv4(server,&name,1000) {{Err(e)=>assert(e == -71),_=>return 1}}\n i=i+1}}
 return 0
}}"#).replace("\\n i", "\n i");
  let out=run(&src,tier,"malformed");assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));worker.join().unwrap();
 }
}

#[test]
fn invalid_names_and_timeouts_never_transmit_a_query() {
 for tier in TIERS {
  let server=UdpSocket::bind("127.0.0.1:0").unwrap();server.set_nonblocking(true).unwrap();let port=server.local_addr().unwrap().port();
  let src=format!(r#"fn check(server: Ipv4Endpoint, name:&[u8], timeout:int) {{
 match std.os.dns_lookup_ipv4(server,name,timeout) {{Err(e)=>assert(e == -22),_=>assert(false)}}
}}
fn main()->int {{
 let server=new Ipv4Endpoint {{address:u32(2130706433),port:u16({port})}}
 let a:[u8;4]=[u8(97),u8(46),u8(46),u8(98)]
 let b:[u8;3]=[u8(97),u8(32),u8(98)]
 let c:[u8;3]=[u8(97),u8(33),u8(98)]
 let d:[u8;64]=[u8(97);64]
 let e:[u8;254]=[u8(97);254]
 let f:[u8;1]=[u8(46)]
 let v:&[u8]=&a
 check(server,v.slice(0,0),100)
 check(server,&a,100)
 check(server,&b,100)
 check(server,&c,100)
 check(server,&d,100)
 check(server,&e,100)
 check(server,&f,100)
 check(server,&a,0)
 check(server,&a,-1)
 return 0
}}"#);
  let out=run(&src,tier,"invalid");assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let mut b=[0;512];assert_eq!(recv_retry(&server,&mut b).unwrap_err().kind(),std::io::ErrorKind::WouldBlock);
 }
}

#[test]
fn configured_nameservers_fail_over_on_servfail_for_both_query_families() {
 for tier in TIERS {for v6 in [false,true] {
  let good=UdpSocket::bind("127.0.0.1:0").unwrap();let port=good.local_addr().unwrap().port();let bad=UdpSocket::bind(("127.0.0.2",port)).unwrap();good.set_read_timeout(Some(Duration::from_secs(90))).unwrap();bad.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
  let worker=thread::spawn(move||{let mut buf=[0u8;512];let(n,peer)=recv_retry(&bad,&mut buf).unwrap();let mut resp=buf[..n].to_vec();resp[2]=0x81;resp[3]=0x82;bad.send_to(&resp,peer).unwrap();let(n,peer)=recv_retry(&good,&mut buf).unwrap();good.send_to(&answer(&buf[..n],if v6{28}else{1}),peer).unwrap();});
  let text=b"nameserver invalid\nnameserver 127.0.0.2\nnameserver 127.0.0.1\n";let bytes=text.iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");let f=if v6{"dns_config_lookup_ipv6"}else{"dns_config_lookup_ipv4"};let verify=if v6{"assert(a.high==2306139568115548160 and a.low==1)"}else{"assert(a==u32(3221225988))"};let src=format!("fn main()->int {{let config:[u8;{}]=[{}]\nlet name:[u8;11]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109)]\nmatch std.os.{f}(&config,&name,1000,u16({port})) {{Err(e)=>return e,Ok(a)=>{verify}}}\nreturn 0}}",text.len(),bytes);let out=run(&src,tier,&format!("failover-{v6}"));assert!(out.status.success(),"{tier:?} {v6}: {}",String::from_utf8_lossy(&out.stderr));worker.join().unwrap();
 }}
}

#[test]
fn configured_search_domain_and_ndots_control_query_order() {
 fn qname(packet:&[u8])->String {let mut p=12;let mut labels=Vec::new();while packet[p]!=0 {let n=packet[p] as usize;p+=1;labels.push(String::from_utf8(packet[p..p+n].to_vec()).unwrap());p+=n;}labels.join(".")}
 for tier in TIERS {
  let server=UdpSocket::bind("127.0.0.1:0").unwrap();server.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let port=server.local_addr().unwrap().port();
  let sequence=[("db.bad.test",false),("db.good.test",true),("a.b.good.test",true),("db",true),("a.b",false),("a.b.good.test",true),("db.override.test",true)];
  let worker=thread::spawn(move||{let mut b=[0;512];for (name,ok) in sequence {let(n,peer)=recv_retry(&server,&mut b).unwrap();assert_eq!(qname(&b[..n]),name);let mut r=answer(&b[..n],1);if !ok {r[3]=0x83;r[7]=0;r.truncate(n);}server.send_to(&r,peer).unwrap();}});
  let cases=[("search bad!.test bad.test good.test\n", "db"),("search good.test\noptions ndots:2\n", "a.b"),("search good.test\n", "db."),("search good.test\n", "a.b"),("search bad.test\ndomain override.test\n", "db")];
  let mut src=String::from("fn main()->int {\n");for (i,(policy,name)) in cases.iter().enumerate(){let config=format!("nameserver 127.0.0.1\n{policy}");let cb=config.bytes().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");let nb=name.bytes().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");src+=&format!("let c{i}:[u8;{}]=[{cb}]\nlet n{i}:[u8;{}]=[{nb}]\nmatch std.os.dns_config_lookup_ipv4(&c{i},&n{i},1000,u16({port})) {{Err(e)=>return e,Ok(a)=>assert(a==u32(3221225988))}}\n",config.len(),name.len());}src+="return 0\n}";
  let out=run(&src,tier,"search");assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));worker.join().unwrap();
 }
}

#[test]
fn search_is_bounded_to_six_suffixes_before_absolute_fallback() {
 fn qname(packet:&[u8])->String {let mut p=12;let mut labels=Vec::new();while packet[p]!=0 {let n=packet[p] as usize;p+=1;labels.push(String::from_utf8(packet[p..p+n].to_vec()).unwrap());p+=n;}labels.join(".")}
 for tier in TIERS {
  let server=UdpSocket::bind("127.0.0.1:0").unwrap();server.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let port=server.local_addr().unwrap().port();
  let worker=thread::spawn(move||{let mut b=[0;512];for i in 0..7 {let(n,peer)=recv_retry(&server,&mut b).unwrap();let name=if i<6 {format!("db.s{i}.test")}else{"db".to_owned()};assert_eq!(qname(&b[..n]),name);let mut r=answer(&b[..n],1);if i<6 {r[3]=0x83;r[7]=0;r.truncate(n);}server.send_to(&r,peer).unwrap();}});
  let text=b"nameserver 127.0.0.1\nsearch s0.test s1.test s2.test s3.test s4.test s5.test s6.test\n";let bytes=text.iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");let src=format!("fn main()->int {{let c:[u8;{}]=[{}]\nlet n:[u8;2]=[u8(100),u8(98)]\nmatch std.os.dns_config_lookup_ipv4(&c,&n,1000,u16({port})) {{Err(e)=>return e,Ok(a)=>assert(a==u32(3221225988))}}\nreturn 0}}",text.len(),bytes);let out=run(&src,tier,"search-max");assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));worker.join().unwrap();
 }
}
#[test]
fn configured_ipv6_resolver_can_answer_ipv4_queries() {
 for tier in TIERS {
  let server=UdpSocket::bind("[::1]:0").unwrap();server.set_read_timeout(Some(Duration::from_secs(90))).unwrap();let port=server.local_addr().unwrap().port();let worker=thread::spawn(move||{let mut b=[0;512];let(n,peer)=recv_retry(&server,&mut b).unwrap();assert_eq!(&b[n-4..n],&[0,1,0,1]);server.send_to(&answer(&b[..n],1),peer).unwrap();});
  let text=b"nameserver ::1\n";let bytes=text.iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");let src=format!("fn main()->int {{let c:[u8;{}]=[{}]\nlet n:[u8;2]=[u8(100),u8(98)]\nmatch std.os.dns_config_lookup_ipv4(&c,&n,1000,u16({port})) {{Err(e)=>return e,Ok(a)=>assert(a==u32(3221225988))}}\nreturn 0}}",text.len(),bytes);let out=run(&src,tier,"config-v6");assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));worker.join().unwrap();
 }
}

#[test]
fn nxdomain_is_terminal_and_failover_stops_after_three_servers() {
 for tier in TIERS {
  let one=UdpSocket::bind("127.0.0.1:0").unwrap();let port=one.local_addr().unwrap().port();let two=UdpSocket::bind(("127.0.0.2",port)).unwrap();let three=UdpSocket::bind(("127.0.0.3",port)).unwrap();let four=UdpSocket::bind(("127.0.0.4",port)).unwrap();for s in [&one,&two,&three] {s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();}four.set_nonblocking(true).unwrap();
  let worker=thread::spawn(move||{let mut b=[0u8;512];for code in [3,2] {let(n,peer)=recv_retry(&one,&mut b).unwrap();let mut r=b[..n].to_vec();r[2]=0x81;r[3]=0x80|code;one.send_to(&r,peer).unwrap();}for server in [two,three] {let(n,peer)=recv_retry(&server,&mut b).unwrap();let mut r=b[..n].to_vec();r[2]=0x81;r[3]=0x82;server.send_to(&r,peer).unwrap();}});
  let config=b"nameserver 127.0.0.1\nnameserver 127.0.0.2\nnameserver 127.0.0.3\nnameserver 127.0.0.4\n";let bytes=config.iter().map(|b|format!("u8({b})")).collect::<Vec<_>>().join(",");let src=format!(r#"fn check(c:&[u8], name:&[u8], expected:int) {{match std.os.dns_config_lookup_ipv4(c,name,1000,u16({port})) {{Err(e)=>assert(e==expected),_=>assert(false)}}}}
fn main()->int {{let c:[u8;{}]=[{}]
let n:[u8;3]=[u8(100),u8(98),u8(46)]
check(&c,&n,-2)
check(&c,&n,-11)
return 0}}"#,config.len(),bytes);let out=run(&src,tier,"server-max");assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));worker.join().unwrap();let mut b=[0;512];assert_eq!(recv_retry(&four,&mut b).unwrap_err().kind(),std::io::ErrorKind::WouldBlock);
 }
}

}
#[test]
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn resolv_conf_parser_chooses_first_numeric_server() {
 use golda::ast::{OptTier,TargetOs};use std::{os::unix::fs::PermissionsExt,process::Command};
 let cases=[("# nameserver 1.2.3.4\nsearch example\nnameserver bad\n nameserver 192.0.2.9 # hi\n",4,0xc0000209u32,0i64,0i64), ("options ndots:1\nnameserver 2001:db8::1\n",6,0,2306139568115548160,1),("nameserver fe80::1%eth0\nnameserver 127.0.0.1\n",4,0x7f000001,0,0),("# empty\n",0,0,0,0)];
 for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {for (idx,(text,family,ipv4,hi,lo)) in cases.iter().enumerate(){let bytes=text.bytes().map(|c|format!("u8({c})")).collect::<Vec<_>>().join(",");let checks=if *family==0 {"Err(e)=>assert(e == -2),_=>return 1".to_owned()} else {format!("Err(e)=>return e,Ok(s)=>assert(s.family==SocketFamily::Ipv{family} and s.ipv4==u32({ipv4}) and s.high=={hi} and s.low=={lo} and s.port==u16(53))")};let src=format!("fn main()->int {{let data:[u8;{}]=[{}]\n match std.os.dns_parse_resolver_config(&data) {{{checks}}}\nreturn 0}}",text.len(),bytes);let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?} case {idx}: {e:?}"));let path=std::env::temp_dir().join(format!("golda-resolv-{}-{tier:?}",std::process::id()));std::fs::write(&path,art.bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=std::fs::remove_file(path);assert!(out.status.success(),"{tier:?} {idx}: {}",String::from_utf8_lossy(&out.stderr));}}
}
#[test]
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn system_resolver_reads_the_bounded_real_config() {
 use golda::ast::{OptTier,TargetOs};use std::{os::unix::fs::PermissionsExt,process::Command};
 let data=std::fs::read("/etc/resolv.conf").unwrap();if data.len()>4096 {return} let bytes=data.iter().map(|c|format!("u8({c})")).collect::<Vec<_>>().join(",");if data.is_empty(){return}
 let src=format!(r#"fn main()->int {{
 let data:[u8;{}]=[{}]
 match std.os.dns_system_resolver() {{
  Err(e)=>match std.os.dns_parse_resolver_config(&data) {{Err(other)=>assert(e==other),_=>return 1}},
  Ok(a)=>match std.os.dns_parse_resolver_config(&data) {{Err(e)=>return e,Ok(b)=>assert(a.family==b.family and a.ipv4==b.ipv4 and a.high==b.high and a.low==b.low and a.port==b.port)}},
 }}
 return 0
}}"#,data.len(),bytes);
 for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let path=std::env::temp_dir().join(format!("golda-resolv-system-{}-{tier:?}",std::process::id()));std::fs::write(&path,art.bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=std::fs::remove_file(path);assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));}
}
#[test]
fn lookup_api_is_typed_and_linux_x86_only() {
 use golda::ast::{OptTier,TargetOs};
 let setup="let name:[u8;1]=[u8(97)]\nlet a=new Ipv4Endpoint {address:u32(2130706433),port:u16(53)}\nlet b=new Ipv6Endpoint {high:0,low:1,port:u16(53),scope_id:u32(0)}\n";
 for call in ["std.os.dns_lookup_ipv4(a,&name,100)","std.os.dns_lookup_ipv6(b,&name,100)","std.os.dns_lookup_ipv4_via_ipv6(b,&name,100)","std.os.dns_lookup_ipv6_via_ipv4(a,&name,100)","std.os.dns_system_resolver()","std.os.dns_system_lookup_ipv4(&name,100)","std.os.dns_system_lookup_ipv6(&name,100)","std.os.dns_config_lookup_ipv4(&name,&name,100,u16(53))","std.os.dns_config_lookup_ipv6(&name,&name,100,u16(53))","std.os.resolve_system_ipv4(&name,100)","std.os.resolve_system_ipv6(&name,100)"] {
  let src=format!("fn main()->int {{{setup} let result={call}\nreturn 0}}");
  for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {let err=golda::compile_source_with_options(&src,target,golda::cpu::CpuFeatures::baseline(),OptTier::O0,None).err().unwrap();assert_eq!(err.code,"E0902","{call} {target:?}: {err:?}");}
 }
 for call in ["std.os.dns_lookup_ipv4(b,&name,100)","std.os.dns_lookup_ipv6(a,&name,100)","std.os.dns_lookup_ipv4(a,&name,true)","std.os.dns_config_lookup_ipv4(&name,&name,100,true)"] {let src=format!("fn main()->int {{{setup} let r={call}\nreturn 0}}");assert!(golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),OptTier::O0,None).is_err());}
}
#[test]
fn system_lookup_entrypoints_compile_all_tiers_without_external_dns() {
 use golda::ast::{OptTier,TargetOs};
 for func in ["dns_system_lookup_ipv4","dns_system_lookup_ipv6"] {
  let src=format!("fn main()->int {{let name:[u8;11]=[u8(101),u8(120),u8(97),u8(109),u8(112),u8(108),u8(101),u8(46),u8(99),u8(111),u8(109)]\n let result=std.os.{func}(&name,100)\nreturn 0}}");
  for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{func} {tier:?}: {e:?}"));}
 }
}

#[path = "support/spawn.rs"]
mod spawn;
