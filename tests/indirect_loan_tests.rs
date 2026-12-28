#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall{func,args}}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn e(x:SirExpr)->SirStmt{SirStmt::Expr(x)}
fn b(slot:usize,init:SirExpr)->SirStmt{SirStmt::Let{slot,init}}
fn alloc()->SirExpr{c(StdFn::AllocBuf,vec![i(4)])}
fn free(s:usize)->SirStmt{e(c(StdFn::FreeBuf,vec![v(s)]))}
fn ret()->SirStmt{SirStmt::Return(Some(i(0)))}
fn view(s:usize)->SirExpr{c(StdFn::SliceFromBuf,vec![v(s),i(4)])}
fn raw(s:usize)->SirExpr{c(StdFn::FatPtrRawPtr,vec![view(s)])}
fn write(dst:usize,value:SirExpr)->SirStmt{e(c(StdFn::BufWrite,vec![v(dst),i(0),value]))}
fn read(src:usize)->SirExpr{c(StdFn::BufRead,vec![v(src),i(0),i(0)])}
fn deref(pointer:SirExpr)->SirStmt{e(c(StdFn::SliceGet{elem_size:8,signed:true,bits:64,is_f32:false},vec![c(StdFn::FatPtrMake,vec![pointer,i(4)]),i(0)]))}
fn slice()->Type{Type::Slice{elem:Box::new(Type::int()),mutable:true}}
fn array()->Type{Type::Array(Box::new(Type::int()),1)}
fn arrview(s:usize)->SirExpr{c(StdFn::SliceFromArray,vec![v(s),i(1)])}
fn set(view:SirExpr,value:SirExpr)->SirStmt{e(c(StdFn::SliceSet{elem_size:8,is_f32:false},vec![view,i(0),value]))}
fn get(view:SirExpr)->SirExpr{c(StdFn::SliceGet{elem_size:8,signed:true,bits:64,is_f32:false},vec![view,i(0)])}
fn p(types:Vec<Type>,body:Vec<SirStmt>)->CompiledProgram{CompiledProgram{funcs:vec![SirFunc{name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals:types.into_iter().enumerate().map(|(s,ty)|LocalSlot{name:format!("v{s}"),qword_count:if matches!(ty,Type::Slice{..}|Type::Str){2}else{1},ty}).collect(),body,span:Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn bad(p:&CompiledProgram){let err=verify_program(p).expect_err("indirect loan was forgotten");assert_eq!(err.code,"E0901");assert!(err.title.contains("lifetime"),"{}",err.title);}
fn good(p:&CompiledProgram){verify_program(p).unwrap();}
fn init_array(slot:usize)->SirStmt{b(slot,SirExpr::ArrayRepeat{slot,val:Box::new(i(0)),len:1})}

#[test]
fn buffer_store_load_retains_loan_after_owner_free(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),free(0),deref(read(1)),free(1),ret()]));
}
#[test]
fn loaded_snapshot_invalidated_even_before_the_owner_free(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),b(2,read(1)),free(0),deref(v(2)),free(1),ret()]));
}
#[test]
fn live_pointee_can_be_read_through_a_buffer_payload(){
    good(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),deref(read(1)),free(0),free(1),ret()]));
}
#[test]
fn numeric_buffer_payload_does_not_borrow_the_container(){
    good(&p(vec![Type::OwnedBuf,Type::int()],vec![b(0,alloc()),write(0,i(7)),b(1,read(0)),free(0),SirStmt::Return(Some(v(1)))]));
}
#[test]
fn slice_aliases_and_subslices_share_the_same_backing_cell(){
    let sub=c(StdFn::SliceSubslice{elem_size:8},vec![v(3),i(0),i(4)]);
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf,slice(),slice()],vec![b(0,alloc()),b(1,alloc()),b(2,view(1)),b(3,v(2)),set(sub,raw(0)),free(0),deref(get(v(2))),free(1),ret()]));
}
#[test]
fn slice_writes_are_visible_to_direct_array_loads(){
    bad(&p(vec![Type::OwnedBuf,array()],vec![b(0,alloc()),init_array(1),set(arrview(1),raw(0)),free(0),deref(SirExpr::Index{base_slot:1,idx:Box::new(i(0)),elem_size:8}),ret()]));
}
#[test]
fn direct_array_store_is_visible_to_slice_loads(){
    bad(&p(vec![Type::OwnedBuf,array()],vec![b(0,alloc()),init_array(1),SirStmt::IndexAssign{base_slot:1,idx:i(0),val:raw(0)},free(0),deref(get(arrview(1))),ret()]));
}
#[test]
fn buf_copy_and_fill_do_not_erase_pointer_payloads(){
    for operation in [e(c(StdFn::BufCopy,vec![v(2),i(0),v(1),i(0),i(1)])),e(c(StdFn::BufFill,vec![v(2),i(0),i(1),raw(0)]))]{
        bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),b(2,alloc()),write(1,raw(0)),operation,free(0),deref(read(2)),free(1),free(2),ret()]));
    }
}
#[test]
fn atomic_stores_and_read_modify_write_retain_loans(){
    for operation in [c(StdFn::AtomicStore,vec![v(1),i(0),raw(0)]),c(StdFn::AtomicFetchAdd,vec![v(1),i(0),raw(0)]),c(StdFn::AtomicCas,vec![v(1),i(0),i(0),raw(0)])]{
        bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),e(operation),free(0),deref(c(StdFn::AtomicLoad,vec![v(1),i(0)])),free(1),ret()]));
    }
}
#[test]
fn copy_of_a_container_owner_preserves_its_indirect_loans(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),b(2,v(1)),free(0),deref(read(2)),free(2),ret()]));
}
#[test]
fn fresh_owner_generation_does_not_revive_loans_in_other_memory(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),free(0),b(0,alloc()),deref(read(1)),free(0),free(1),ret()]));
}
#[test]
fn branch_only_store_is_a_possible_indirect_loan(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),SirStmt::If{cond:SirExpr::Bool(true),then_body:vec![write(1,raw(0))],else_body:vec![]},free(0),deref(read(1)),free(1),ret()]));
}
#[test]
fn unknown_pointer_places_are_not_treated_as_clean_memory(){
    bad(&p(vec![Type::OwnedBuf],vec![b(0,alloc()),deref(i(1234)),free(0),ret()]));
}
#[test]
fn weak_partial_overwrite_does_not_certify_that_a_loan_was_erased(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),write(1,i(0)),free(0),e(read(1)),free(1),ret()]));
}
#[test]
fn owned_return_cannot_hide_a_local_loan_in_the_buffer(){
    let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),free(0),SirStmt::Return(Some(v(1)))]);q.funcs[0].ret_ty=Type::OwnedBuf;bad(&q);
}
#[test]
fn external_destination_cannot_retain_a_local_resource_loan(){
    let mut q=p(vec![Type::OwnedBuf,slice()],vec![b(0,alloc()),set(v(1),raw(0)),free(0),ret()]);q.funcs[0].params.push(("out".into(),slice(),1));bad(&q);
}
#[test]
fn transitive_pointer_chains_keep_each_memory_payload(){
    // outer -> middle -> pointee. Freeing pointee does not invalidate outer's
    // address, but must invalidate the payload recovered from middle.
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),b(2,alloc()),write(1,raw(0)),write(2,raw(1)),free(0),deref(get(c(StdFn::FatPtrMake,vec![read(2),i(4)]))),free(1),free(2),ret()]));
}

#[test]
fn callee_memory_effects_cannot_silently_drop_indirect_loans(){
    let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),e(SirExpr::Call{func_name:"stash".into(),args:vec![view(1),raw(0)]}),free(0),deref(read(1)),free(1),ret()]);
    let mut helper=p(vec![slice(),Type::int()],vec![set(v(0),v(1)),ret()]).funcs.remove(0);helper.name="stash".into();helper.params=vec![("out".into(),slice(),0),("word".into(),Type::int(),1)];q.funcs.push(helper);bad(&q);
}
#[test]
fn opaque_call_cannot_read_an_already_invalid_reachable_payload(){
    let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,raw(0)),free(0),e(SirExpr::Call{func_name:"read".into(),args:vec![view(1)]}),free(1),ret()]);
    let mut helper=p(vec![slice()],vec![e(get(v(0))),ret()]).funcs.remove(0);helper.name="read".into();helper.params=vec![("in".into(),slice(),0)];q.funcs.push(helper);bad(&q);
}
#[test]
fn memory_only_helper_still_rejects_literal_unresolved_places(){
    bad(&p(vec![],vec![deref(i(1234)),ret()]));
}
#[test]
fn vector_copy_preserves_borrowed_payloads(){
    bad(&p(vec![Type::OwnedBuf,array(),array()],vec![b(0,alloc()),init_array(1),init_array(2),set(arrview(1),raw(0)),SirStmt::SimdVecLoop{kind:VecLoopKind::CopyFillI64,dst_slot:2,src_a:1,src_b:None,len:1,non_temporal:false},free(0),deref(get(arrview(2))),ret()]));
    // FMA also reads the existing destination, not just its two source arrays.
    let floats=Type::Array(Box::new(Type::Float(0)),1);
    bad(&p(vec![Type::OwnedBuf,floats.clone(),floats.clone(),floats],vec![b(0,alloc()),
        b(1,SirExpr::ArrayRepeat {slot:1,val:Box::new(c(StdFn::BitsToFloat,vec![raw(0)])),len:1}),
        b(2,SirExpr::ArrayRepeat {slot:2,val:Box::new(SirExpr::FloatBits(0)),len:1}),
        b(3,SirExpr::ArrayRepeat {slot:3,val:Box::new(SirExpr::FloatBits(0)),len:1}),free(0),
        SirStmt::SimdVecLoop {kind:VecLoopKind::FmaF64,dst_slot:1,src_a:2,src_b:Some(3),len:1,non_temporal:false},ret()]));
    // Dynamic length is a read too, even though it is not an expression node.
    bad(&p(vec![Type::OwnedBuf,array(),array(),Type::int()],vec![b(0,alloc()),init_array(1),init_array(2),b(3,raw(0)),free(0),
        SirStmt::SimdVecLoop {kind:VecLoopKind::ScaleBiasI64 {mul_k:1,add_b:0,dyn_len_slot:Some(3)},dst_slot:2,src_a:1,src_b:None,len:1,non_temporal:false},ret()]));
}
#[test]
fn numeric_intrinsics_cannot_erase_owner_loans() {
    // Each result is storable as scalar bits even though it is no longer
    // certified as a pointer. Retirement must invalidate it in that storage.
    for transformed in [
        c(StdFn::WrappingAdd,vec![raw(0),i(0)]),
        c(StdFn::FloatToBits,vec![c(StdFn::BitsToFloat,vec![raw(0)])]),
    ] {
        bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(1,transformed),free(0),e(read(1)),free(1),ret()]));
    }
}

#[test]
fn cfg_join_preserves_a_store_on_one_predecessor(){
    let blocks=vec![SirCfgBlock{id:0,stmts:vec![],term:SirCfgTerm::Branch{cond:SirExpr::Bool(true),then_bb:1,else_bb:2}},SirCfgBlock{id:1,stmts:vec![write(1,raw(0))],term:SirCfgTerm::Jump(3)},SirCfgBlock{id:2,stmts:vec![],term:SirCfgTerm::Jump(3)},SirCfgBlock{id:3,stmts:vec![free(0),deref(read(1)),free(1)],term:SirCfgTerm::Return(Some(i(0)))}];
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),SirStmt::CfgGraph{entry:0,blocks}]));
}
#[test]
fn loop_backedge_cannot_reset_a_stored_loan_to_clean(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),SirStmt::While{cond:SirExpr::Bool(true),body:vec![write(1,raw(0))]},free(0),deref(read(1)),free(1),ret()]));
}
#[test]
fn memory_place_budget_is_a_failure_not_a_partial_success(){
    let mut types=vec![Type::OwnedBuf];types.extend((0..128).map(|_|array()));bad(&p(types,vec![b(0,alloc()),free(0),ret()]));
}
#[test]
fn exhaustive_single_cell_traces_match_an_independent_loan_model(){
    // Store/load/free/use; 4^5 schedules. The reference has no compiler transfer
    // helpers. Weak updates intentionally cannot erase earlier payload loans.
    for encoded in 0..1024usize {
        let mut code=encoded;let mut alive=true;let mut cell=false;let mut cell_invalid=false;
        let mut snapshot=None;let mut snapshot_invalid=false;let mut valid=true;
        let mut body=vec![b(0,alloc()),b(1,alloc())];
        for _ in 0..5{match code%4 {
            0=>{valid&=alive;cell=true;body.push(write(1,raw(0)));}
            1=>{valid&=!cell_invalid;snapshot=Some(cell);snapshot_invalid=cell_invalid;body.push(b(2,read(1)));}
            2=>{valid&=alive;alive=false;cell_invalid|=cell;snapshot_invalid|=snapshot==Some(true);body.push(free(0));}
            3=>{valid&=snapshot.is_some()&&!snapshot_invalid;body.push(e(v(2)));}
            _=>unreachable!(),
        }code/=4;}
        if alive{body.push(free(0));}body.push(free(1));body.push(ret());
        let result=verify_program(&p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],body));
        assert_eq!(result.is_ok(),valid,"indirect trace {encoded}: {result:?}");
    }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_live_indirect_payload_roundtrip(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let q=p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,alloc()),write(0,i(7)),write(1,raw(0)),e(c(StdFn::Println,vec![i(0),get(c(StdFn::FatPtrMake,vec![read(1),i(4)]))])),free(0),free(1),ret()]);
    let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&q,TargetOs::LinuxX86_64).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_indirect_loans_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_7: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_7;},Err(e)=>panic!("{e}")
    }
}
    let _=std::fs::remove_dir_all(dir);let result=result.unwrap();assert_eq!(result.status.code(),Some(0));assert_eq!(result.stdout,b"7\n");
}

#[test]
fn fat_length_cannot_launder_a_pointer_loan_into_a_clean_word(){
    let forged=c(StdFn::FatPtrMake,vec![i(0),raw(0)]);
    bad(&p(vec![Type::OwnedBuf,Type::int()],vec![b(0,alloc()),b(1,c(StdFn::FatPtrRawLen,vec![forged])),free(0),e(v(1)),ret()]));
}
#[test]
fn resource_derived_allocation_size_requires_a_header_contract(){
    bad(&p(vec![Type::OwnedBuf,Type::OwnedBuf],vec![b(0,alloc()),b(1,c(StdFn::AllocBuf,vec![raw(0)])),free(0),free(1),ret()]));
}
#[test]
fn known_clean_slice_length_remains_an_independent_scalar(){
    good(&p(vec![Type::OwnedBuf,Type::int()],vec![b(0,alloc()),b(1,c(StdFn::SliceLen,vec![view(0)])),free(0),SirStmt::Return(Some(v(1)))]));
}
#[test]
fn opaque_resource_return_does_not_discard_possible_header_loans(){
    let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],vec![b(0,alloc()),b(1,SirExpr::Call{func_name:"make".into(),args:vec![raw(0)]}),b(2,c(StdFn::BufLen,vec![v(1)])),free(1),free(0),e(v(2)),ret()]);
    let mut helper=p(vec![Type::int(),Type::OwnedBuf],vec![b(1,c(StdFn::AllocBuf,vec![v(0)])),SirStmt::Return(Some(v(1)))]).funcs.remove(0);helper.name="make".into();helper.ret_ty=Type::OwnedBuf;helper.params=vec![("capacity".into(),Type::int(),0)];q.funcs.push(helper);bad(&q);
}
#[test]
fn typed_heap_header_metadata_preserves_loans_without_borrowing_its_container(){
    for helper in [false,true]{for retire_source in [false,true]{
        let size=if helper{SirExpr::Call {func_name:"make".into(),args:vec![raw(0)]}}else{c(StdFn::AllocBuf,vec![raw(0)])};
        let mut body=vec![b(0,alloc()),b(1,size),b(2,c(StdFn::BufLen,vec![v(1)])),free(1)];
        if retire_source{body.push(free(0));}body.push(e(v(2)));if !retire_source{body.push(free(0));}body.push(ret());
        let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],body);
        if helper{let mut make=p(vec![Type::int(),Type::OwnedBuf],vec![b(1,c(StdFn::AllocBuf,vec![v(0)])),SirStmt::Return(Some(v(1)))]).funcs.remove(0);make.name="make".into();make.ret_ty=Type::OwnedBuf;make.params=vec![("n".into(),Type::int(),0)];q.funcs.push(make);}
        if retire_source{bad(&q)}else{good(&q)}
    }}
}
#[test]
fn typed_slice_count_metadata_does_not_disappear_at_a_helper_boundary(){
    for retire_source in [false,true]{
        let mut body=vec![b(0,alloc()),b(1,alloc()),b(2,c(StdFn::SliceFromBuf,vec![v(1),raw(0)])),b(3,SirExpr::Call {func_name:"length".into(),args:vec![v(2)]})];
        if retire_source{body.push(free(0));}body.push(e(v(3)));if !retire_source{body.push(free(0));}body.extend([free(1),ret()]);
        let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf,slice(),Type::int()],body);
        let mut length=p(vec![slice()],vec![SirStmt::Return(Some(c(StdFn::SliceLen,vec![v(0)])))]).funcs.remove(0);length.name="length".into();length.params=vec![("s".into(),slice(),0)];q.funcs.push(length);
        if retire_source{bad(&q)}else{good(&q)}
    }
}
#[test]
fn metadata_projection_survives_pack_subview_and_container_retirement(){
    for transform in 0..3{for helper in [false,true]{for retire_source in [false,true]{
        let transformed=match transform{
            0=>v(2),
            1=>c(StdFn::SliceSubslice {elem_size:8},vec![v(2),i(0),i(4)]),
            _=>c(StdFn::FatPtrMake,vec![c(StdFn::FatPtrRawPtr,vec![v(2)]),c(StdFn::FatPtrRawLen,vec![v(2)])]),
        };
        let length=if helper{SirExpr::Call {func_name:"length".into(),args:vec![v(3)]}}else{c(StdFn::SliceLen,vec![v(3)])};
        let mut body=vec![b(0,alloc()),b(1,alloc()),b(2,c(StdFn::SliceFromBuf,vec![v(1),raw(0)])),b(3,transformed),b(4,length),free(1)];
        if retire_source{body.push(free(0));}body.push(e(v(4)));if !retire_source{body.push(free(0));}body.push(ret());
        let mut q=p(vec![Type::OwnedBuf,Type::OwnedBuf,slice(),slice(),Type::int()],body);
        if helper{let mut length=p(vec![slice()],vec![SirStmt::Return(Some(c(StdFn::SliceLen,vec![v(0)])))]).funcs.remove(0);length.name="length".into();length.params=vec![("s".into(),slice(),0)];q.funcs.push(length);}
        assert_eq!(verify_program(&q).is_ok(),!retire_source,"transform={transform}, helper={helper}, retired={retire_source}");
    }}}
}
#[test]
fn metadata_depth_fallback_cannot_certify_a_clean_length_snapshot(){
    let condition=SirExpr::Binary {op:BinOp::Eq,lhs:Box::new(v(0)),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    let decrement=SirExpr::Binary {op:BinOp::Sub,lhs:Box::new(v(0)),rhs:Box::new(i(1)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    let mut helper=p(vec![Type::int(),Type::int(),Type::OwnedBuf,Type::int()],vec![SirStmt::If {cond:condition,then_body:vec![b(2,c(StdFn::AllocBuf,vec![v(1)])),b(3,c(StdFn::BufLen,vec![v(2)])),free(2),SirStmt::Return(Some(v(3)))],else_body:vec![SirStmt::Return(Some(SirExpr::Call {func_name:"size".into(),args:vec![decrement,v(1)]}))]}]).funcs.remove(0);
    helper.name="size".into();helper.params=vec![("depth".into(),Type::int(),0),("capacity".into(),Type::int(),1)];
    for depth in [1,7,31,33,40]{let mut q=p(vec![Type::OwnedBuf,Type::int()],vec![b(0,alloc()),b(1,SirExpr::Call {func_name:"size".into(),args:vec![i(depth),raw(0)]}),free(0),e(v(1)),ret()]);q.funcs.push(helper.clone());bad(&q);}
}

#[path = "support/spawn.rs"]
mod spawn;
