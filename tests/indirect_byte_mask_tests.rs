#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn e(x:SirExpr)->SirStmt{SirStmt::Expr(x)}
fn bind(s:usize,x:SirExpr)->SirStmt{SirStmt::Let {slot:s,init:x}}
fn ret(x:SirExpr)->SirStmt{SirStmt::Return(Some(x))}
fn byte()->Type{Type::BitInt {signed:false,bits:8}}
fn array(t:Type,n:usize)->Type{Type::Array(Box::new(t),n)}
fn slice(t:Type)->Type{Type::Slice {elem:Box::new(t),mutable:true}}
fn p(types:Vec<Type>,body:Vec<SirStmt>)->CompiledProgram{
    let locals=types.into_iter().enumerate().map(|(s,t)|LocalSlot {name:format!("v{s}"),qword_count:t.byte_size(&[]).div_ceil(8).max(1),ty:t}).collect();
    CompiledProgram {funcs:vec![SirFunc {name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals,body,span:Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}
fn view(s:usize,n:i64)->SirExpr{c(StdFn::SliceFromArray,vec![v(s),i(n)])}
fn sub(x:SirExpr,a:i64,b:i64)->SirExpr{c(StdFn::SliceSubslice {elem_size:1},vec![x,i(a),i(b)])}
fn put(x:SirExpr,index:SirExpr)->SirStmt{e(c(StdFn::SliceSet {elem_size:1,is_f32:false},vec![x,index,i(42)]))}
fn get(x:SirExpr,index:SirExpr)->SirExpr{c(StdFn::SliceGet {elem_size:1,signed:false,bits:8,is_f32:false},vec![x,index])}
fn direct(s:usize,index:i64)->SirExpr{SirExpr::Index {base_slot:s,idx:Box::new(i(index)),elem_size:1}}
fn store(s:usize,index:i64)->SirStmt{SirStmt::IndexAssign {base_slot:s,idx:i(index),val:i(42)}}
fn good(x:&CompiledProgram){verify_program(x).unwrap();}
fn bad(x:&CompiledProgram,part:&str){let err=verify_program(x).unwrap_err();assert_eq!(err.code,"E0901");assert!(err.title.contains(part),"{} (wanted {part})",err.title);}
fn raw(x:SirExpr)->SirExpr{c(StdFn::FatPtrRawPtr,vec![x])}
fn pack(x:SirExpr,n:i64)->SirExpr{c(StdFn::FatPtrMake,vec![x,i(n)])}
fn add(x:SirExpr,n:i64)->SirExpr{SirExpr::Binary {op:BinOp::Add,lhs:Box::new(x),rhs:Box::new(i(n)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(n)}}

#[test]
fn forming_a_view_does_not_claim_its_payload_is_initialized(){
    let test=p(vec![array(byte(),3),slice(byte())],vec![bind(1,view(0,3)),ret(c(StdFn::SliceLen,vec![v(1)]))]);good(&test);
    let mut test=test;test.funcs[0].body.push(e(get(v(1),i(0))));test.funcs[0].body.swap(1,2);bad(&test,"initialization");
}
#[test]
fn direct_and_indirect_accesses_share_one_byte_mask(){
    good(&p(vec![array(byte(),3)],vec![store(0,1),ret(get(view(0,3),i(1)))]));
    good(&p(vec![array(byte(),3)],vec![put(view(0,3),i(1)),ret(direct(0,1))]));
    bad(&p(vec![array(byte(),3)],vec![put(view(0,3),i(1)),ret(direct(0,0))]),"initialization");
}
#[test]
fn an_indirect_write_does_not_initialize_a_neighbour_in_the_same_qword(){
    for written in 0..3{for read in 0..3{
        let test=p(vec![array(byte(),3)],vec![put(view(0,3),i(written)),ret(get(view(0,3),i(read)))]);
        if written==read{good(&test)}else{bad(&test,"initialization")}
    }}
}
#[test]
fn every_supported_integer_storage_width_uses_its_own_physical_bytes(){
    for signed in [false,true]{for bits in [1,7,8,9,16,17,23,24,31,32,33,40,63,64]{
        let t=Type::BitInt {signed,bits};let size=t.byte_size(&[]) as u8;
        for read in 0..3{
            let write=e(c(StdFn::SliceSet {elem_size:size,is_f32:false},vec![view(0,3),i(1),i(1)]));
            let load=e(c(StdFn::SliceGet {elem_size:size,signed,bits,is_f32:false},vec![view(0,3),i(read)]));
            let test=p(vec![array(t.clone(),3)],vec![write,load,ret(i(0))]);
            if read==1{good(&test)}else{bad(&test,"initialization")}
        }
    }}
}
#[test]
fn partial_f32_view_writes_do_not_initialize_the_other_half_of_a_qword(){
    let write=e(c(StdFn::SliceSet {elem_size:4,is_f32:true},vec![view(0,2),i(0),SirExpr::FloatBits(1.5f64.to_bits())]));
    for read in 0..2{
        let load=e(c(StdFn::SliceGet {elem_size:4,signed:true,bits:32,is_f32:true},vec![view(0,2),i(read)]));
        let test=p(vec![array(Type::F32,2)],vec![write.clone(),load,ret(i(0))]);
        if read==0{good(&test)}else{bad(&test,"initialization")}
    }
}
#[test]
fn subslices_keep_absolute_object_offsets_instead_of_restarting_at_zero(){
    good(&p(vec![array(byte(),4)],vec![put(sub(view(0,4),2,3),i(0)),ret(direct(0,2))]));
    bad(&p(vec![array(byte(),4)],vec![put(sub(view(0,4),2,3),i(0)),ret(direct(0,0))]),"initialization");
    good(&p(vec![array(byte(),4)],vec![store(0,2),ret(get(sub(sub(view(0,4),1,4),1,2),i(0)))]));
}
#[test]
fn raw_projection_offset_and_repack_preserve_byte_identity(){
    let shifted=pack(add(raw(view(0,4)),2),1);
    good(&p(vec![array(byte(),4)],vec![put(shifted.clone(),i(0)),ret(direct(0,2))]));
    bad(&p(vec![array(byte(),4)],vec![put(shifted,i(0)),ret(direct(0,0))]),"initialization");
}
#[test]
fn a_dynamic_offset_does_not_create_definite_byte_facts(){
    let mut test=p(vec![array(byte(),2),Type::int()],vec![put(view(0,2),v(1)),ret(direct(0,0))]);
    test.funcs[0].params=vec![("index".into(),Type::int(),1)];bad(&test,"initialization");
}
#[test]
fn a_dynamic_read_requires_every_possible_byte_in_its_view(){
    let mut test=p(vec![array(byte(),2),Type::int()],vec![store(0,0),ret(get(view(0,2),v(1)))]);
    test.funcs[0].params=vec![("index".into(),Type::int(),1)];bad(&test,"initialization");
    test.funcs[0].body.insert(1,store(0,1));good(&test);
}
#[test]
fn dynamic_read_of_a_fully_initialized_subview_does_not_require_the_parent(){
    let mut test=p(vec![array(byte(),4),Type::int()],vec![store(0,2),ret(get(sub(view(0,4),2,3),v(1)))]);
    test.funcs[0].params=vec![("index".into(),Type::int(),1)];good(&test);
}
#[test]
fn merged_alias_writes_are_weak_not_definite_writes_to_every_object(){
    let choice=SirExpr::Select {cond:Box::new(v(2)),then_val:Box::new(view(0,2)),else_val:Box::new(view(1,2))};
    let mut test=p(vec![array(byte(),2),array(byte(),2),Type::Bool],vec![put(choice,i(0)),ret(direct(0,0))]);
    test.funcs[0].params=vec![("choice".into(),Type::Bool,2)];bad(&test,"initialization");
}
#[test]
fn merged_alias_reads_require_all_possible_origins(){
    let choice=SirExpr::Select {cond:Box::new(v(2)),then_val:Box::new(view(0,2)),else_val:Box::new(view(1,2))};
    let mut test=p(vec![array(byte(),2),array(byte(),2),Type::Bool],vec![store(0,0),ret(get(choice,i(0)))]);
    test.funcs[0].params=vec![("choice".into(),Type::Bool,2)];bad(&test,"initialization");
    test.funcs[0].body.insert(1,store(1,0));good(&test);
}
#[test]
fn cfg_predecessors_intersect_bytes_not_objects_or_containing_words(){
    for other in [0,1]{
        let mut test=p(vec![array(byte(),2),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![put(view(0,2),i(0))],else_body:vec![put(view(0,2),i(other))]},ret(direct(0,0))]);
        test.funcs[0].params=vec![("choice".into(),Type::Bool,1)];
        if other==0{good(&test)}else{bad(&test,"initialization")}
    }
}
#[test]
fn loop_backedges_cannot_initialize_the_zero_iteration_path(){
    let mut test=p(vec![array(byte(),2),Type::Bool],vec![SirStmt::While {cond:v(1),body:vec![put(view(0,2),i(0)),SirStmt::Break]},ret(direct(0,0))]);
    test.funcs[0].params=vec![("run".into(),Type::Bool,1)];bad(&test,"initialization");
    test.funcs[0].body.insert(0,store(0,0));good(&test);
}
#[test]
fn whole_view_reductions_require_exact_view_bytes_not_parent_padding(){
    let sum=|x|c(StdFn::SliceSum {elem_size:1,signed:false,bits:8},vec![x]);
    good(&p(vec![array(byte(),3)],vec![store(0,1),ret(sum(sub(view(0,3),1,2)))]));
    bad(&p(vec![array(byte(),3)],vec![store(0,1),ret(sum(view(0,3)))]),"initialization");
    good(&p(vec![array(byte(),0)],vec![ret(sum(view(0,0)))]));
}
#[test]
fn raw_pointer_snapshot_keeps_the_old_object_when_a_view_is_rebound(){
    let mut test=p(vec![array(byte(),2),array(byte(),2),slice(byte()),Type::int()],vec![bind(2,view(0,2)),bind(3,raw(v(2))),SirStmt::Assign {slot:2,val:view(1,2)},put(v(2),i(0)),ret(get(pack(v(3),2),i(0)))]);
    bad(&test,"initialization");test.funcs[0].body.insert(0,store(0,0));good(&test);
}
#[test]
fn call_boundaries_apply_checked_byte_effects_without_initializing_neighbours(){
    let st=slice(byte());let mut test=p(vec![array(byte(),2)],vec![e(SirExpr::Call {func_name:"write".into(),args:vec![view(0,2)]}),ret(direct(0,0))]);
    let mut helper=p(vec![st.clone()],vec![put(v(0),i(0)),ret(i(0))]).funcs.remove(0);helper.name="write".into();helper.params=vec![("out".into(),st,0)];test.funcs.push(helper);
    good(&test);test.funcs[0].body[1]=ret(direct(0,1));bad(&test,"initialization");
}
#[test]
fn repeated_allocation_site_creates_a_fresh_snapshot_each_iteration(){
    let test=p(vec![Type::OwnedBuf,slice(byte()),Type::int()],vec![SirStmt::ForRange {iter_slot:2,start:i(0),end:i(3),body:vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::SliceFromBuf,vec![v(0),i(2)])),e(get(v(1),i(0))),e(c(StdFn::FreeBuf,vec![v(0)]))],is_parallel:false},ret(i(0))]);good(&test);
}
#[test]
fn old_raw_snapshot_cannot_be_revived_by_rebinding_the_owner(){
    let test=p(vec![Type::OwnedBuf,Type::int()],vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,raw(c(StdFn::SliceFromBuf,vec![v(0),i(2)]))),e(c(StdFn::FreeBuf,vec![v(0)])),bind(0,c(StdFn::AllocBuf,vec![i(2)])),e(get(pack(v(1),2),i(0))),e(c(StdFn::FreeBuf,vec![v(0)])),ret(i(0))]);bad(&test,"invalid");
}
#[test]
fn fresh_borrow_after_an_owner_move_uses_the_same_initialized_allocation(){
    let test=p(vec![Type::OwnedBuf,Type::OwnedBuf,slice(byte())],vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,v(0)),bind(2,c(StdFn::SliceFromBuf,vec![v(1),i(2)])),e(get(v(2),i(0))),e(c(StdFn::FreeBuf,vec![v(1)])),ret(i(0))]);good(&test);
}
#[test]
fn rejected_edit_cannot_publish_a_stale_initialized_byte_receipt(){
    let test=p(vec![array(byte(),2)],vec![put(view(0,2),i(0)),ret(direct(0,0))]);
    let revision=golda::verified::VerifiedRevision::new(test).unwrap();let mut edit=revision.edit();let f0=revision.function_id(&revision.program().funcs[0].name).unwrap();edit.function_mut(&f0).unwrap().body.remove(0);assert!(edit.commit().is_err());good(revision.program());
}
#[test]
fn static_direct_store_outside_the_object_is_rejected_even_when_fully_initialized(){
    let test=p(vec![array(byte(),2)],vec![bind(0,SirExpr::ArrayRepeat {slot:0,val:Box::new(i(0)),len:2}),store(0,2),ret(i(0))]);bad(&test,"outside object extent");
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_partial_views_and_direct_reads_share_real_storage(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let test=p(vec![array(byte(),3)],vec![put(sub(view(0,3),1,2),i(0)),ret(direct(0,1))]);
    let dir=std::env::temp_dir().join(format!("golda_indirect_masks_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();
    for (index,tier) in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3].into_iter().enumerate(){
        let mut candidate=test.clone();golda::tiers::optimize_program_with_tier(&mut candidate,tier,&golda::cpu::CpuFeatures::baseline(),None).unwrap();
        let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&candidate,TargetOs::LinuxX86_64).unwrap();
        let file=dir.join(format!("test{index}"));std::fs::write(&file,bytes).unwrap();std::fs::set_permissions(&file,std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut out=None;'golda_spawn_6: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&file))), std::path::Path::new(&(&file))) {
Ok(r)=>{out=Some(r);break 'golda_spawn_6;},Err(e)=>panic!("{e}")
    }
}
        assert_eq!(out.unwrap().status.code(),Some(42),"{tier:?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn finite_store_schedule_oracle_compares_direct_and_indirect_masks(){
    for bits in [8,9,23,64]{
        let elem=Type::BitInt {signed:false,bits};let size=elem.byte_size(&[]) as u8;
        for schedule in 0..64usize{
            let mut writes=Vec::new();let mut initialized=vec![false;3*size as usize];let mut code=schedule;
            for _ in 0..3{let n=code%4;code/=4;if n<3{writes.push(e(c(StdFn::SliceSet {elem_size:size,is_f32:false},vec![view(0,3),i(n as i64),i(1)])));for byte in &mut initialized[n*size as usize..(n+1)*size as usize]{*byte=true;}}}
            for read in 0..3{for indirect in [false,true]{
                let load=if indirect{c(StdFn::SliceGet {elem_size:size,signed:false,bits,is_f32:false},vec![view(0,3),i(read as i64)])}else{SirExpr::Index {base_slot:0,idx:Box::new(i(read as i64)),elem_size:size as usize}};
                let mut body=writes.clone();body.push(e(load));body.push(ret(i(0)));let test=p(vec![array(elem.clone(),3)],body);
                let expected=initialized[read*size as usize..(read+1)*size as usize].iter().all(|b|*b);
                if expected{good(&test)}else{bad(&test,"initialization")}
            }}
        }
    }
}
#[test]
fn indirect_masks_cross_bitmap_words_without_certifying_padding(){
    let test=p(vec![array(byte(),67)],vec![put(view(0,67),i(64)),ret(direct(0,64))]);good(&test);
    let mut wrong=test.clone();wrong.funcs[0].body[1]=ret(direct(0,63));bad(&wrong,"initialization");
    let mut wrong=test;wrong.funcs[0].body[1]=ret(direct(0,65));bad(&wrong,"initialization");
}

#[test]
fn arithmetic_index_is_evaluated_not_inherited_from_equal_operands(){
    let write=put(view(0,4),add(i(1),1));
    bad(&p(vec![array(byte(),4)],vec![write.clone(),ret(direct(0,1))]),"initialization");
    good(&p(vec![array(byte(),4)],vec![write,ret(direct(0,2))]));
}
#[test]
fn unclassified_numeric_intrinsics_do_not_fabricate_an_index_snapshot(){
    bad(&p(vec![array(byte(),4)],vec![put(view(0,4),c(StdFn::Popcnt,vec![i(3)])),ret(direct(0,3))]),"initialization");
}
#[test]
fn arithmetic_extent_cannot_reuse_the_constant_of_one_operand(){
    let packed=c(StdFn::FatPtrMake,vec![raw(view(0,1)),add(i(1),1)]);
    bad(&p(vec![array(byte(),1)],vec![ret(c(StdFn::SliceLen,vec![packed]))]),"byte extent");
}
#[test]
fn numeric_intrinsics_cannot_forward_an_address_descriptor_as_identity(){
    let computed=c(StdFn::Abs,vec![raw(view(0,2))]);
    bad(&p(vec![array(byte(),2)],vec![bind(0,SirExpr::ArrayRepeat {slot:0,val:Box::new(i(0)),len:2}),ret(c(StdFn::SliceLen,vec![pack(computed,1)]))]),"checked byte descriptor");
}

#[path = "support/spawn.rs"]
mod spawn;
