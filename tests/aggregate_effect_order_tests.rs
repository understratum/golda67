#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
fn native(source:&str,label:&str){
    for (index,tier)in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3].into_iter().enumerate(){
        let artifact=golda::compile_source_with_options(source,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{label} {tier:?}: {}",e.title));
        let reference=golda::memory_oracle::execute(&artifact.program,&[],Default::default()).unwrap_or_else(|e|panic!("{label} {tier:?} concrete memory oracle: {e:?}"));
        assert_eq!(reference.return_code,42,"{label} {tier:?} concrete memory oracle");
        #[cfg(all(target_os="linux",target_arch="x86_64"))]{
            use std::{os::unix::fs::PermissionsExt,process::Command};
            let dir=std::env::temp_dir().join(format!("golda_effect_order_{}_{label}_{index}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,artifact.bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut output=None;'golda_spawn_0: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{output=Some(r);break 'golda_spawn_0},Err(e)=>panic!("{e}")
    }
}
            std::fs::remove_dir_all(dir).unwrap();assert_eq!(output.unwrap().status.code(),Some(42),"{label} {tier:?}");
        }
    }
}
#[test]
fn pending_aggregate_effects_keep_short_circuit_and_select_guards(){
    native(r#"
struct Flag { ok: bool }
fn step(s: &mut [int]) -> Flag {
    s[0]=s[0]+1
    return Flag::{ok:true}
}
fn main() -> int {
    let mut a=[0]
    let x=black_box(false) and step(&mut a).ok
    let y=black_box(true) or step(&mut a).ok
    let z=if black_box(true) {step(&mut a).ok} else {step(&mut a).ok}
    return a[0]+41
}
"#,"conditional");
}
#[test]
fn pending_aggregate_while_condition_executes_on_every_backedge(){
    native(r#"
struct Flag { ok: bool }
fn step(s: &mut [int]) -> Flag {
    s[0]=s[0]+1
    return Flag::{ok:s[0]<4}
}
fn main() -> int {
    let mut a=[0]
    while step(&mut a).ok { continue }
    return a[0]+38
}
"#,"while");
}
#[test]
fn aggregate_preludes_do_not_overtake_earlier_operand_snapshots(){
    for (case,expr)in ["a[0]+step(&mut a).value","sum(a[0],step(&mut a).value)","Record::{second:a[0],first:step(&mut a).value}.total()","elements[0]+2","[a[0],step(&mut a).value][0]+2","max(a[0],step(&mut a).value)+1"].into_iter().enumerate(){
        let prefix=if case==3{"let elements=[a[0],step(&mut a).value]"}else{""};
        let source=format!(r#"
struct Boxed {{value:int}}
struct Record {{first:int,second:int}}
impl Record {{ fn total(self) -> int {{return self.first+self.second}} }}
fn sum(x:int,y:int)->int {{return x+y}}
fn step(s:&mut[int])->Boxed {{s[0]=s[0]+1\n return Boxed::{{value:2}}}}
fn main()->int {{let mut a=[1]\n {prefix}\n let result={expr}\n return result+39}}
"#).replace("\\n","\n");
        native(&source,&format!("snapshot{case}"));
    }
}
#[test]
fn aggregate_fallback_preludes_are_lazy_for_owner_and_array_reads(){
    for buffer in [false,true]{for index in [-1,0,2]{
        let read=if buffer{format!("buf_read(b,black_box({index}),step(&mut a).value)")}else{format!("get_or(data,black_box({index}),step(&mut a).value)")};
        let offset=if index==0{42}else{41};
        let source=format!(r#"
struct Boxed {{value:int}}
fn step(s:&mut[int])->Boxed {{s[0]=s[0]+1\n return Boxed::{{value:7}}}}
fn main()->int {{let mut a=[0]\n let data:[int;1]=[7]\n let b=alloc_buf(1)\n let x={read}\n free_buf(b)\n return a[0]+{offset}}}
"#).replace("\\n","\n");
        native(&source,&format!("fallback_{buffer}_{index}"));
    }}
}
#[test]
fn sroa_and_ssa_preserve_snapshot_constructor_field_dependencies(){
    native(r#"
struct Pair {x:int,y:int}
fn make(x:int)->Pair {return Pair::{x:x,y:x+1}}
fn sum(a:Pair,b:Pair)->int {return a.x+a.y+b.x+b.y}
fn main()->int {
    let a=make(black_box(6))
    let b=make(black_box(8))
    let r=sum(b,make(black_box(0)))
    return r+a.x+a.y+11
}
"#,"snapshot_dependencies");
}
#[test]
fn indexed_assignment_captures_address_and_compound_value_once_before_rhs(){
    for (case,statement,tail) in [
        (0,"data[count[0]&1]=step(&mut count).value","data[0]+40"),
        (1,"data[choose(&mut count)]+=2","data[0]+count[0]-1"),
        (2,"data[0]+=step(&mut data).value","data[0]"),
    ]{
        let initial=if case==0{"[0,0]"}else{"[40,0]"};
        let source=format!(r#"
struct Boxed {{value:int}}
fn step(s:&mut[int])->Boxed {{s[0]=s[0]+1\n return Boxed::{{value:2}}}}
fn choose(s:&mut[int])->int[0..1] {{s[0]=s[0]+1\n return 0}}
fn main()->int {{let mut data={initial}\n let mut count=[0]\n {statement}\n return {tail}}}
"#).replace("\\n","\n");
        native(&source,&format!("assignment_capture_{case}"));
    }
}
#[test]
fn slice_and_field_compound_assignments_preserve_lvalue_evaluation(){
    for (case,body,initial) in [
        (0,"s[c[0]&1]=step(c).value\n return s[0]+40","[0,0]"),
        (1,"s[choose(c)]+=2\n return s[0]+c[0]-1","[40,0]"),
        (2,"s[0]+=step(s).value\n return s[0]","[40,0]"),
        (3,"let mut b=Boxed::{value:40}\n b.value+=step(c).value\n return b.value","[0,0]"),
    ]{
        let source=format!(r#"
struct Boxed {{value:int}}
fn step(s:&mut[int])->Boxed {{s[0]=s[0]+1\n return Boxed::{{value:2}}}}
fn choose(s:&mut[int])->int[0..1] {{s[0]=s[0]+1\n return 0}}
fn apply(s:&mut[int],c:&mut[int])->int {{{body}}}
fn main()->int {{let mut data={initial}\n let mut count=[0]\n return apply(&mut data,&mut count)}}
"#).replace("\\n","\n");
        native(&source,&format!("slice_field_capture_{case}"));
    }
}
#[test]
fn memory_intrinsic_arguments_capture_values_without_copying_the_target(){
    native(r#"
struct Boxed {value:int}
fn step(s:&mut[int])->Boxed {s[0]=s[0]+1
 return Boxed::{value:2}}
fn main()->int {
    let mut index=[0]
    let b=alloc_buf(2)
    buf_write(b,index[0],step(&mut index).value)
    let result=buf_read(b,0,0)
    free_buf(b)
    return result+40
}
"#,"intrinsic_index_capture");
}

#[path = "support/spawn.rs"]
mod spawn;
