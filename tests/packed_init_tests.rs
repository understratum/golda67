#![forbid(unsafe_code)]
//! Independent byte-mask oracle for direct packed local storage. No indirect
//! pointer validity or refinement annotation is assumed by these tests.
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn program(elem:Type,len:usize,body:Vec<SirStmt>)->CompiledProgram {
    let size=match elem {Type::F32=>4,Type::BitInt {bits,..}=>usize::from(bits).div_ceil(8).next_power_of_two(),_=>unreachable!()};
    CompiledProgram {funcs:vec![SirFunc {name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,
        locals:vec![LocalSlot {name:"packed".into(),ty:Type::Array(Box::new(elem),len),qword_count:(size*len).div_ceil(8).max(1)}],
        body,span:Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}
fn value(float:bool)->SirExpr {if float {SirExpr::FloatBits(1.25f64.to_bits())} else {SirExpr::Int(1)}}
fn store(index:SirExpr,float:bool)->SirStmt {SirStmt::IndexAssign {base_slot:0,idx:index,val:value(float)}}
fn read(index:usize,size:usize)->SirStmt {SirStmt::Expr(SirExpr::Index {base_slot:0,idx:Box::new(SirExpr::Int(index as i64)),elem_size:size})}
fn done()->SirStmt {SirStmt::Return(Some(SirExpr::Int(0)))}
fn unknown(index:i64)->SirExpr {SirExpr::StdCall {func:StdFn::BlackBox,args:vec![SirExpr::Int(index)]}}
fn accepted(p:&CompiledProgram,want:bool) {
    match verify_program(p) {
        Ok(_)=>assert!(want,"uninitialized packed read accepted"),
        Err(e)=>{assert!(!want,"unexpected rejection: {}",e.title);assert_eq!(e.code,"E0901");assert!(e.title.contains("initialization"),"{}",e.title);}
    }
}
#[test]
fn packed_byte_oracle_covers_neighbours_repeats_and_dynamic_writes() {
    let mut types:Vec<_>=[1,7,8,9,16,17,23,24,31,32].into_iter().map(|bits|Type::BitInt {signed:false,bits}).collect();
    types.push(Type::F32);
    // 11 layouts * 256 write schedules * 3 reads = 8,448 comparisons.
    for elem in types {
        let float=elem==Type::F32;
        let size=match elem {Type::F32=>4,Type::BitInt {bits,..}=>usize::from(bits).div_ceil(8).next_power_of_two(),_=>unreachable!()};
        for schedule in 0..256 {
            let mut code=schedule;let mut bytes=vec![false;3*size];let mut body=Vec::new();
            for _ in 0..4 {
                let index=code%4;code/=4;
                if index==3 {body.push(store(unknown(0),float));}
                else {body.push(store(SirExpr::Int(index as i64),float));for byte in &mut bytes[index*size..(index+1)*size]{*byte=true;}}
            }
            for index in 0..3 {
                let mut test=body.clone();test.push(read(index,size));test.push(done());
                accepted(&program(elem.clone(),3,test),bytes[index*size..(index+1)*size].iter().all(|b|*b));
            }
        }
    }
}
#[test]
fn packed_cfg_meets_bytes_not_containing_words() {
    let elem=Type::BitInt {signed:false,bits:8};
    let branch=|other|SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![store(SirExpr::Int(0),false)],else_body:other};
    accepted(&program(elem.clone(),3,vec![branch(vec![store(SirExpr::Int(1),false)]),read(0,1),done()]),false);
    accepted(&program(elem.clone(),3,vec![branch(vec![store(SirExpr::Int(0),false)]),read(0,1),done()]),true);
    accepted(&program(elem.clone(),3,vec![branch(vec![done()]),read(0,1),done()]),true);
    // Explicit backedge, including its zero-iteration path.
    let blocks=vec![
        SirCfgBlock {id:0,stmts:vec![],term:SirCfgTerm::Branch {cond:SirExpr::Bool(true),then_bb:1,else_bb:2}},
        SirCfgBlock {id:1,stmts:vec![store(SirExpr::Int(0),false)],term:SirCfgTerm::Jump(0)},
        SirCfgBlock {id:2,stmts:vec![read(0,1)],term:SirCfgTerm::Return(Some(SirExpr::Int(0)))},
    ];
    let graph=SirStmt::CfgGraph {entry:0,blocks};
    accepted(&program(elem.clone(),3,vec![graph.clone()]),false);
    accepted(&program(elem,3,vec![store(SirExpr::Int(0),false),graph]),true);
}
#[test]
fn whole_array_reads_require_all_logical_bytes_but_not_frame_padding() {
    for (bits,len) in [(1,3),(9,5),(23,17),(32,33)] {
        let elem=Type::BitInt {signed:true,bits};let size=usize::from(bits).div_ceil(8).next_power_of_two();
        let mut body:Vec<_>=(0..len).map(|i|store(SirExpr::Int(i as i64),false)).collect();
        body.push(SirStmt::Expr(SirExpr::Var(0)));body.push(done());
        accepted(&program(elem.clone(),len,body.clone()),true);
        body.remove(len/2);accepted(&program(elem.clone(),len,body),false);
        // Cross a 64-fact boundary without certifying the next byte/element.
        if len*size>64 {
            accepted(&program(elem.clone(),len,vec![store(SirExpr::Int((64/size) as i64),false),read(64/size,size),done()]),true);
            accepted(&program(elem,len,vec![store(SirExpr::Int((64/size-1) as i64),false),read(64/size,size),done()]),false);
        }
    }
}
#[test]
fn packed_parameters_and_full_initializers_define_all_bytes() {
    let elem=Type::F32;
    let mut p=program(elem.clone(),3,vec![read(2,4),done()]);
    let ty=p.funcs[0].locals[0].ty.clone();p.funcs[0].params.push(("packed".into(),ty,0));accepted(&p,true);
    for init in [SirExpr::ArrayRepeat {slot:0,val:Box::new(value(true)),len:3},SirExpr::ArrayLit {slot:0,elems:vec![value(true);3]}] {
        accepted(&program(elem.clone(),3,vec![SirStmt::Let {slot:0,init},read(2,4),done()]),true);
    }
    // Knowing the runtime index does not follow from a BlackBox annotation.
    accepted(&program(elem,3,vec![store(SirExpr::Int(0),true),SirStmt::Expr(SirExpr::Index {base_slot:0,idx:Box::new(unknown(0)),elem_size:4}),done()]),false);
}
#[test]
fn packed_future_writes_and_exhausted_fact_budget_are_not_proof() {
    let elem=Type::BitInt {signed:false,bits:8};
    accepted(&program(elem.clone(),3,vec![read(0,1),store(SirExpr::Int(0),false),done()]),false);
    let p=program(elem,1_000_001,vec![done()]);
    let e=verify_program(&p).expect_err("byte fact budget must fail closed");
    assert_eq!(e.code,"E0901");assert!(e.title.contains("initialization fact limit"),"{}",e.title);
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_partial_packed_writes_match_checked_byte_extents() {
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let dir=std::env::temp_dir().join(format!("golda_p4_packed_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();
    for bits in [1,8,9,16,23,32] {
        let size=usize::from(bits).div_ceil(8).next_power_of_two();
        let index=9;
        let p=program(Type::BitInt {signed:false,bits},11,vec![store(SirExpr::Int(index),false),SirStmt::Return(Some(SirExpr::Index {base_slot:0,idx:Box::new(SirExpr::Int(index)),elem_size:size}))]);
        let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap();
        let path=dir.join(format!("u{bits}"));std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut result=None;
        'golda_spawn_16: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path)))  {

            Ok(r)=>{result=Some(r);break 'golda_spawn_16;},Err(e)=>panic!("{e}"),

    }
}
        assert_eq!(result.unwrap().status.code(),Some(1),"u{bits}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[path = "support/spawn.rs"]
mod spawn;
