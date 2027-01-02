#![forbid(unsafe_code)]
//! Temporary B0 harness. Expected byte provenance is composed from fixture
//! fragments, not by porting the production import scanner/mapping algorithm.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native {
    use super::*;
    use std::{fs,path::{Path,PathBuf},process::{Command,Output},os::unix::fs::{PermissionsExt,symlink},sync::{OnceLock,atomic::{AtomicUsize,Ordering}}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    struct Temp(PathBuf);impl Temp {fn new()->Self{let p=std::env::temp_dir().join(format!("golda_map_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir_all(&p).unwrap();Self(p)}}impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn exe(bytes:&[u8],p:&Path){fs::write(p,bytes).unwrap();fs::set_permissions(p,fs::Permissions::from_mode(0o700)).unwrap();}
    fn run(c:&mut Command)->Output{
        let path = c.get_program().to_os_string();
        crate::spawn::try_output_command(c, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{error}"))
    }
    fn ok(r:&Output){assert_eq!(r.status.code(),Some(0),"{} {}",String::from_utf8_lossy(&r.stdout),String::from_utf8_lossy(&r.stderr));}
    fn source(body:&str)->String{format!("import \"{}/selfhost/driver/project_source_map.gld\"\n{body}",env!("CARGO_MANIFEST_DIR"))}
    fn arts(path:&Path)->Vec<Vec<u8>>{let mut out=Vec::new();for tier in TIERS{let a=golda::compile_file_with_options(path,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();out.push(a.bytes);out.push(golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&a.program,TargetOs::LinuxX86_64,&CpuFeatures::baseline(),false,true).unwrap());}out}
    fn tools()->&'static Vec<Vec<u8>>{static TOOLS:OnceLock<Vec<Vec<u8>>>=OnceLock::new();TOOLS.get_or_init(||{let t=Temp::new();let p=t.0.join("tool.gld");fs::write(&p,source(r#"
fn number(n:int){print_int(n)\nprint("|")}
fn main()->int{
let mut paths:[u8;4096]=[u8(0);4096]
let mut sources:[u8;4096]=[u8(0);4096]
let mut nodes:[int;128]=[0;128]
let mut state:[int;4]=[0;4]
let mut stack:[int;16]=[0;16]
let mut order:[int;16]=[0;16]
let mut grey:[int;1]=[0;1]
let mut black:[int;1]=[0;1]
let mut scratch:[u8;4096]=[u8(0);4096]
match project_graph(host_arg_at(1),&mut paths,&mut sources,&mut nodes,&mut state,&mut stack,&mut order,&mut grey,&mut black,&mut scratch){
Err(code)=>{number(code)\nreturn 1},Ok(count)=>{
let table:&[int]=(&nodes).slice(0,count*8)
let sequence:&[int]=(&order).slice(0,count)
let total=project_map_validate(&paths,&sources,table,sequence).unwrap_or(-1)
assert(total>=0)
if host_arg_at(2)=="emit"{
assert(project_emit_mapped(1,&paths,&sources,table,sequence).unwrap_or(-1)==total)
return 0
}
for offset in 0..total+1{
let fallback=ProjectLocation::{node:-1,source:-1,kind:-1,line:-1,column:-1}
let location=project_map_locate(&paths,&sources,table,sequence,offset).unwrap_or(fallback)
number(location.node)\nnumber(location.source)\nnumber(location.kind)\nnumber(location.line)\nnumber(location.column)\nprint("\n")
}
assert(project_map_locate(&paths,&sources,table,sequence,total+1).is_err())
assert(project_map_locate(&paths,&sources,table,sequence,-1).is_err())
return 0
},}
}
"#).replace("\\nprint", "\nprint").replace("\\nreturn", "\nreturn").replace("\\nnumber", "\nnumber" )).unwrap();arts(&p)})}
    // Build expected output from explicit copied/deleted fragments and inserted
    // LFs. CR and UTF-8 continuation bytes are counted as source bytes.
    fn copied(out:&mut Vec<u8>,map:&mut Vec<[usize;5]>,node:usize,text:&[u8],start:usize,end:usize){for at in start..end{out.push(text[at]);map.push(point(node,text,at,1));}}
    fn point(node:usize,text:&[u8],at:usize,kind:usize)->[usize;5]{let line=text[..at].iter().filter(|&&b|b==b'\n').count()+1;let col=at-text[..at].iter().rposition(|&b|b==b'\n').map_or(0,|i|i+1)+1;[node,at,kind,line,col]}
    fn inserted(out:&mut Vec<u8>,map:&mut Vec<[usize;5]>,node:usize,text:&[u8],at:usize,kind:usize){out.push(b'\n');map.push(point(node,text,at,kind));}
    fn decode(bytes:&[u8])->Vec<[usize;5]>{String::from_utf8(bytes.to_vec()).unwrap().lines().map(|l|{let a:Vec<_>=l.split('|').filter(|s|!s.is_empty()).map(|s|s.parse::<usize>().unwrap()).collect();a.try_into().unwrap()}).collect()}

    #[test]
    fn every_bundle_byte_maps_to_independent_original_fragment_including_utf8_crlf_and_cycles(){
        let t=Temp::new();let root=t.0.join("главный файл.gld");
        let prefix="// π\r\nimport std.math;\r\n";let directive="import \"модуль.gld\";";let suffix=" // tail\r\nfn main()->int{return 0}";
        let root_text=format!("{prefix}{directive}{suffix}");let child=b"import \"alias.gld\";\n// child has no code";
        fs::write(&root,&root_text).unwrap();fs::write(t.0.join("модуль.gld"),child).unwrap();symlink("главный файл.gld",t.0.join("alias.gld")).unwrap();
        let mut expected=Vec::new();let mut map=Vec::new();let child_cut=b"import \"alias.gld\";".len();
        inserted(&mut expected,&mut map,1,child,0,2);copied(&mut expected,&mut map,1,child,child_cut,child.len());inserted(&mut expected,&mut map,1,child,child.len(),3);
        copied(&mut expected,&mut map,0,root_text.as_bytes(),0,prefix.len());inserted(&mut expected,&mut map,0,root_text.as_bytes(),prefix.len(),2);copied(&mut expected,&mut map,0,root_text.as_bytes(),prefix.len()+directive.len(),root_text.len());inserted(&mut expected,&mut map,0,root_text.as_bytes(),root_text.len(),3);map.push(point(0,root_text.as_bytes(),root_text.len(),4));
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("tool{i}"));exe(bytes,&tool);let emit=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root).arg("emit"));ok(&emit);assert_eq!(emit.stdout,expected);let output=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root).arg("map"));ok(&output);assert_eq!(decode(&output.stdout),map,"mode {i}");}
    }

    #[test]
    fn adjacent_imports_diamond_hardlinks_and_empty_module_have_unambiguous_boundaries(){
        let t=Temp::new();let root=t.0.join("root.gld");let text=b"import \"a\";import \"b\";import \"hard\";X";fs::write(&root,text).unwrap();fs::write(t.0.join("a"),b"").unwrap();fs::write(t.0.join("b"),b"import \"a\";Y").unwrap();fs::hard_link(t.0.join("a"),t.0.join("hard")).unwrap();
        let mut expected=Vec::new();let mut map=Vec::new();inserted(&mut expected,&mut map,1,b"",0,3);let b=b"import \"a\";Y";inserted(&mut expected,&mut map,2,b,0,2);copied(&mut expected,&mut map,2,b,b.len()-1,b.len());inserted(&mut expected,&mut map,2,b,b.len(),3);
        for at in [0,11,22]{inserted(&mut expected,&mut map,0,text,at,2);}copied(&mut expected,&mut map,0,text,text.len()-1,text.len());inserted(&mut expected,&mut map,0,text,text.len(),3);map.push(point(0,text,text.len(),4));
        for(i,bytes)in tools().iter().enumerate(){let tool=t.0.join(format!("tool{i}"));exe(bytes,&tool);let output=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root).arg("map"));ok(&output);assert_eq!(decode(&output.stdout),map);let output=run(crate::spawn::executable_command(std::path::Path::new(&(&tool))).arg(&root).arg("emit"));ok(&output);assert_eq!(output.stdout,expected);}
    }

    #[test]
    fn malformed_snapshot_tables_and_cross_fragment_spans_fail_before_output(){
        let t=Temp::new();let p=t.0.join("checks.gld");
        let prelude="fn main()->int{let paths:[u8;2]=[u8(97),u8(98)]\nlet sources:[u8;2]=[u8(65),u8(66)]\nlet mut nodes:[int;16]=[1,1,0,1,0,1,0,2,1,2,1,1,1,1,0,2]\nlet mut order:[int;2]=[0,1]\n";
        let cases=[
            "order[1]=0\nassert(project_emit_mapped(1,&paths,&sources,&nodes,&order).is_err())",
            "order[1]=2\nassert(project_map_validate(&paths,&sources,&nodes,&order).is_err())",
            "nodes[12]=0\nassert(project_map_validate(&paths,&sources,&nodes,&order).is_err())",
            "nodes[4]=9223372036854775807\nassert(project_map_validate(&paths,&sources,&nodes,&order).is_err())",
            "nodes[3]=-1\nassert(project_map_validate(&paths,&sources,&nodes,&order).is_err())",
            "nodes[7]=1\nassert(project_map_validate(&paths,&sources,&nodes,&order).is_err())",
            "nodes[5]=3\nassert(project_map_validate(&paths,&sources,&nodes,&order).is_err())",
            "let f=ProjectSourceSpan::{node:-1,start:-1,end:-1,line:-1,column:-1}\nlet s=project_map_span(&paths,&sources,&nodes,&order,0,1).unwrap_or(f)\nassert(s.node==0 and s.start==0 and s.end==1 and s.line==1 and s.column==1)",
            "assert(project_map_span(&paths,&sources,&nodes,&order,0,3).is_err())",
            "assert(project_map_span(&paths,&sources,&nodes,&order,1,2).is_err())",
            "assert(project_map_span(&paths,&sources,&nodes,&order,2,1).is_err())",
        ];
        for(case,body)in cases.iter().enumerate(){fs::write(&p,source(&format!("{prelude}{body}\nreturn 0}}"))).unwrap();for(i,bytes)in arts(&p).iter().enumerate(){let tool=t.0.join(format!("checks{case}_{i}"));exe(bytes,&tool);let r=run(&mut crate::spawn::executable_command(std::path::Path::new(&(tool))));ok(&r);assert!(r.stdout.is_empty());}}
    }
}

#[path = "support/spawn.rs"]
mod spawn;
