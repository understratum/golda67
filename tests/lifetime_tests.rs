#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn call(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall{func,args}}
fn expr(e:SirExpr)->SirStmt{SirStmt::Expr(e)}
fn var(s:usize)->SirExpr{SirExpr::Var(s)}
fn alloc()->SirExpr{call(StdFn::AllocBuf,vec![SirExpr::Int(4)])}
fn free(s:usize)->SirStmt{expr(call(StdFn::FreeBuf,vec![var(s)]))}
fn bind(s:usize,e:SirExpr)->SirStmt{SirStmt::Let{slot:s,init:e}}
fn ret()->SirStmt{SirStmt::Return(Some(SirExpr::Int(0)))}
fn slice()->Type{Type::Slice{elem:Box::new(Type::int()),mutable:false}}
fn view(s:usize)->SirExpr{call(StdFn::SliceFromBuf,vec![var(s),SirExpr::Int(4)])}
fn sum(s:usize)->SirStmt{expr(call(StdFn::SliceSum{elem_size:8,signed:true,bits:64},vec![var(s)]))}
fn function(name:&str,types:Vec<Type>,body:Vec<SirStmt>)->SirFunc{SirFunc{name:name.into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals:types.into_iter().enumerate().map(|(i,ty)|LocalSlot{name:format!("v{i}"),qword_count:if matches!(ty,Type::Slice{..}|Type::Str){2}else{1},ty}).collect(),body,span:Span::new(0,0)}}
fn program(types:Vec<Type>,body:Vec<SirStmt>)->CompiledProgram{CompiledProgram{funcs:vec![function("main",types,body)],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn good(p:&CompiledProgram){verify_program(p).unwrap();}
fn bad(p:&CompiledProgram){let e=verify_program(p).expect_err("invalid resource lifetime accepted");assert_eq!(e.code,"E0901");assert!(e.title.contains("lifetime")||e.title.contains("ownership"),"{}",e.title);}
#[test]
fn direct_use_after_free_and_double_free(){
    for op in [free(0),expr(call(StdFn::BufLen,vec![var(0)])),expr(call(StdFn::BufRead,vec![var(0),SirExpr::Int(0),SirExpr::Int(0)]))]{bad(&program(vec![Type::OwnedBuf],vec![bind(0,alloc()),free(0),op,ret()]));}
}
#[test]
fn moves_consume_the_source_not_the_destination(){
    let mut p=program(vec![Type::OwnedBuf,Type::OwnedBuf],vec![bind(0,alloc()),bind(1,var(0)),free(1),ret()]);good(&p);p.funcs[0].body.insert(2,expr(call(StdFn::BufLen,vec![var(0)])));bad(&p);
}
#[test]
fn caller_linear_parameters_are_moves(){
    let mut consume=function("consume",vec![Type::OwnedBuf],vec![free(0),ret()]);consume.params.push(("v0".into(),Type::OwnedBuf,0));
    let mut p=program(vec![Type::OwnedBuf],vec![bind(0,alloc()),expr(SirExpr::Call{func_name:"consume".into(),args:vec![var(0)]}),ret()]);p.funcs.push(consume);good(&p);p.funcs[0].body.insert(2,free(0));bad(&p);
}
#[test]
fn live_owner_overwrite_and_exit_are_rejected(){
    bad(&program(vec![Type::OwnedBuf],vec![bind(0,alloc()),bind(0,alloc()),free(0),ret()]));
    bad(&program(vec![Type::OwnedBuf],vec![bind(0,alloc()),ret()]));
    bad(&program(vec![Type::OwnedBuf],vec![bind(0,alloc())]));
}
#[test]
fn possible_leak_at_diamond_join_is_not_hidden_by_must_init(){
    let mut p=program(vec![Type::OwnedBuf],vec![bind(0,alloc()),SirStmt::If{cond:SirExpr::Bool(true),then_body:vec![free(0)],else_body:vec![]},ret()]);bad(&p);
    let SirStmt::If{else_body,..}=&mut p.funcs[0].body[1]else{unreachable!()};else_body.push(free(0));good(&p);
}
#[test]
fn consume_on_one_branch_forbids_later_use(){
    bad(&program(vec![Type::OwnedBuf],vec![bind(0,alloc()),SirStmt::If{cond:SirExpr::Bool(true),then_body:vec![free(0)],else_body:vec![]},free(0),ret()]));
}
#[test]
fn loop_cannot_consume_one_owner_twice(){
    bad(&program(vec![Type::OwnedBuf],vec![bind(0,alloc()),SirStmt::While{cond:SirExpr::Bool(true),body:vec![free(0)]},ret()]));
    good(&program(vec![Type::OwnedBuf],vec![SirStmt::While{cond:SirExpr::Bool(true),body:vec![bind(0,alloc()),free(0)]},ret()]));
}
#[test]
fn borrowed_alias_cannot_outlive_free(){
    bad(&program(vec![Type::OwnedBuf,slice()],vec![bind(0,alloc()),bind(1,view(0)),free(0),sum(1),ret()]));
    good(&program(vec![Type::OwnedBuf,slice()],vec![bind(0,alloc()),bind(1,view(0)),sum(1),free(0),ret()]));
}
#[test]
fn copying_alias_and_raw_roundtrip_do_not_erase_the_loan(){
    let raw=call(StdFn::FatPtrRawPtr,vec![var(1)]);let rebuilt=call(StdFn::FatPtrMake,vec![var(2),SirExpr::Int(4)]);
    bad(&program(vec![Type::OwnedBuf,slice(),Type::int(),slice()],vec![bind(0,alloc()),bind(1,view(0)),bind(2,raw),free(0),bind(3,rebuilt),sum(3),ret()]));
    bad(&program(vec![Type::OwnedBuf,slice(),slice()],vec![bind(0,alloc()),bind(1,view(0)),bind(2,var(1)),free(0),sum(2),ret()]));
}
#[test]
fn rebinding_owner_and_fresh_borrow_do_not_revive_old_alias(){
    bad(&program(vec![Type::OwnedBuf,slice(),slice()],vec![bind(0,alloc()),bind(1,view(0)),free(0),bind(0,alloc()),bind(2,view(0)),sum(1),free(0),ret()]));
    good(&program(vec![Type::OwnedBuf,slice()],vec![bind(0,alloc()),bind(1,view(0)),free(0),bind(0,alloc()),bind(1,view(0)),sum(1),free(0),ret()]));
}
#[test]
fn moving_owner_conservatively_invalidates_its_existing_borrows(){
    bad(&program(vec![Type::OwnedBuf,Type::OwnedBuf,slice()],vec![bind(0,alloc()),bind(2,view(0)),bind(1,var(0)),sum(2),free(1),ret()]));
}
#[test]
fn read_before_free_produces_an_independent_scalar(){
    good(&program(vec![Type::OwnedBuf,slice(),Type::int()],vec![bind(0,alloc()),bind(1,view(0)),bind(2,call(StdFn::SliceSum{elem_size:8,signed:true,bits:64},vec![var(1)])),free(0),SirStmt::Return(Some(var(2)))]));
}
#[test]
fn cfg_paths_invalidate_borrowed_aliases(){
    let blocks=vec![SirCfgBlock{id:0,stmts:vec![],term:SirCfgTerm::Branch{cond:SirExpr::Bool(true),then_bb:1,else_bb:2}},SirCfgBlock{id:1,stmts:vec![free(0)],term:SirCfgTerm::Jump(3)},SirCfgBlock{id:2,stmts:vec![free(0)],term:SirCfgTerm::Jump(3)},SirCfgBlock{id:3,stmts:vec![sum(1)],term:SirCfgTerm::Return(Some(SirExpr::Int(0)))}];
    bad(&program(vec![Type::OwnedBuf,slice()],vec![bind(0,alloc()),bind(1,view(0)),SirStmt::CfgGraph{entry:0,blocks}]));
}
#[test]
fn borrowing_owned_parameter_cannot_be_returned(){
    let mut p=program(vec![Type::OwnedBuf,slice()],vec![bind(1,view(0)),free(0),SirStmt::Return(Some(var(1)))]);p.funcs[0].params.push(("v0".into(),Type::OwnedBuf,0));p.funcs[0].ret_ty=slice();bad(&p);
}
#[test]
fn dma_state_transitions_consume_the_previous_handle(){
    let mut p=program(vec![Type::DmaBuf,Type::DmaInFlight,Type::DmaBuf],vec![bind(0,call(StdFn::DmaAlloc,vec![SirExpr::Int(8)])),bind(1,call(StdFn::DmaSubmit,vec![var(0)])),bind(2,call(StdFn::DmaComplete,vec![var(1)])),expr(call(StdFn::DmaFree,vec![var(2)])),ret()]);good(&p);
    p.funcs[0].body.insert(2,expr(call(StdFn::DmaRead,vec![var(0),SirExpr::Int(0),SirExpr::Int(8)])));bad(&p);
}
#[test]
fn order_dependent_sibling_read_consume_is_rejected(){
    let read=call(StdFn::BufRead,vec![var(0),SirExpr::Int(0),SirExpr::Int(0)]);let drop=SirExpr::Call{func_name:"consume".into(),args:vec![var(0)]};
    let mut p=program(vec![Type::OwnedBuf],vec![bind(0,alloc()),SirStmt::Return(Some(SirExpr::Binary{op:BinOp::Add,lhs:Box::new(read),rhs:Box::new(drop),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()}))]);
    let mut consume=function("consume",vec![Type::OwnedBuf],vec![free(0),ret()]);consume.params.push(("v0".into(),Type::OwnedBuf,0));p.funcs.push(consume);bad(&p);
}
#[test]
fn returning_an_owner_transfers_it_without_leaking(){
    let mut p=program(vec![Type::OwnedBuf],vec![bind(0,alloc()),SirStmt::Return(Some(var(0)))]);p.funcs[0].ret_ty=Type::OwnedBuf;good(&p);
}
#[test]
fn source_alias_use_after_free_rejected_before_emission(){
    let src="fn main() -> int { let b = alloc_buf(4)\nlet s: &[int] = slice_from_buf(b, 4)\nfree_buf(b)\nreturn slice_sum(s) }";
    let e=golda::compile_to_sir_with_tier(src,OptTier::O0).unwrap_err();assert!(e.contains("E0901")&&e.contains("lifetime"),"{e}");
}
#[test]
fn linear_struct_fields_are_tracked_without_relaxing_array_storage(){
    bad(&program(vec![Type::Array(Box::new(Type::OwnedBuf),1)],vec![ret()]));
    let ty=Type::Struct("OwnerField".into());
    let definition=||StructDef{name:"OwnerField".into(),fields:vec![("owner".into(),Type::OwnedBuf)],span:Span::new(0,0)};
    let value=||SirExpr::StructLit{slot:0,fields:vec![alloc()]};
    let mut leaking=program(vec![ty.clone()],vec![bind(0,value()),ret()]);
    leaking.structs.push(definition());
    bad(&leaking);
    let mut consumed=program(vec![ty],vec![
        bind(0,value()),
        expr(call(StdFn::FreeBuf,vec![SirExpr::FieldLoad{base_slot:0,offset_slots:0}])),
        ret(),
    ]);
    consumed.structs.push(definition());
    good(&consumed);
}

#[test]
fn exhaustive_small_direct_owner_traces_match_independent_state_machine(){
    // Independent finite reference model: no compiler/frontend transfer helper.
    // Nop/acquire/read/free, all 4^5 sequences, including reacquire and overwrite.
    for encoded in 0..4usize.pow(5){
        let mut code=encoded;let mut body=Vec::new();let mut live=false;let mut valid=true;
        for _ in 0..5 {match code%4 {
            0=>body.push(expr(SirExpr::Int(0))),
            1=>{valid&=!live;live=true;body.push(bind(0,alloc()));}
            2=>{valid&=live;body.push(expr(call(StdFn::BufLen,vec![var(0)])));}
            3=>{valid&=live;live=false;body.push(free(0));}
            _=>unreachable!(),
        }code/=4;}
        valid&=!live;body.push(ret());
        let result=verify_program(&program(vec![Type::OwnedBuf],body));
        assert_eq!(result.is_ok(),valid,"trace {encoded}: {result:?}");
    }
}
#[test]
fn exhaustive_owner_diamonds_match_path_sensitive_reference_model(){
    // Two instructions per branch, then one after the join. Check all paths
    // independently: a live owner at any exit, an overwrite, or a read/free
    // after a move makes the whole program invalid.
    fn step(op:usize,live:&mut bool,valid:&mut bool)->SirStmt {
        match op {
            0=>expr(SirExpr::Int(0)),
            1=>{*valid &= !*live;*live=true;bind(0,alloc())},
            2=>{*valid &= *live;expr(call(StdFn::BufLen,vec![var(0)]))},
            3=>{*valid &= *live;*live=false;free(0)},
            _=>unreachable!(),
        }
    }
    for encoded in 0..4usize.pow(5){
        let mut code=encoded;let mut ops=[0;5];for op in &mut ops{*op=code%4;code/=4;}
        let mut a=false;let mut b=false;let mut va=true;let mut vb=true;
        let then_body=vec![step(ops[0],&mut a,&mut va),step(ops[1],&mut a,&mut va)];
        let else_body=vec![step(ops[2],&mut b,&mut vb),step(ops[3],&mut b,&mut vb)];
        let suffix=step(ops[4],&mut a,&mut va);let _=step(ops[4],&mut b,&mut vb);
        let valid=va&&vb&&!a&&!b;
        let p=program(vec![Type::OwnedBuf],vec![SirStmt::If{cond:SirExpr::Bool(true),then_body,else_body},suffix,ret()]);
        let result=verify_program(&p);
        assert_eq!(result.is_ok(),valid,"diamond trace {encoded}: {result:?}");
    }
}
#[test]
fn an_old_alias_stays_invalid_across_a_loop_reborrow_site(){
    let p=program(vec![Type::OwnedBuf,slice(),slice()],vec![bind(0,alloc()),bind(1,view(0)),SirStmt::While{cond:SirExpr::Bool(true),body:vec![free(0),bind(0,alloc()),bind(2,view(0)),sum(1),SirStmt::Assign{slot:1,val:var(2)}]},free(0),ret()]);bad(&p);
}
#[test]
fn partial_field_updates_do_not_erase_an_embedded_loan(){
    let raw=call(StdFn::FatPtrRawPtr,vec![view(0)]);
    let mut p=program(vec![Type::OwnedBuf,Type::Struct("Carrier".into())],vec![bind(0,alloc()),bind(1,SirExpr::StructLit{slot:1,fields:vec![raw]}),free(0),expr(SirExpr::FieldLoad{base_slot:1,offset_slots:0}),ret()]);
    p.structs.push(StructDef{name:"Carrier".into(),fields:vec![("raw".into(),Type::int())],span:Span::new(0,0)});bad(&p);
}
#[test]
fn source_valid_buffer_slice_sequence_remains_accepted_at_all_tiers(){
    let src="fn main() -> int { let b = alloc_buf(4)\nbuf_write(b, 0, 7)\nlet s: &[int] = slice_from_buf(b, 4)\nlet total = slice_sum(s)\nfree_buf(b)\nreturn total }";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{golda::compile_to_sir_with_tier(src,tier).unwrap();}
}

#[test]
fn unowned_resource_temporaries_are_not_silently_leaked(){
    bad(&program(vec![],vec![expr(alloc()),ret()]));
    bad(&program(vec![],vec![expr(call(StdFn::BufLen,vec![alloc()])),ret()]));
    bad(&program(vec![],vec![expr(call(StdFn::SliceLen,vec![call(StdFn::SliceFromBuf,vec![alloc(),SirExpr::Int(4)])])),ret()]));
    good(&program(vec![],vec![expr(call(StdFn::FreeBuf,vec![alloc()])),ret()]));
}

#[test]
fn every_linear_intrinsic_result_requires_a_consumer(){
    let future=||call(StdFn::SchedSpawn,vec![SirExpr::Int(1),SirExpr::Int(7)]);
    let channel=||call(StdFn::ChanCreate,vec![]);
    let irq=||call(StdFn::IrqClaim,vec![SirExpr::Int(1)]);
    for value in [future(),call(StdFn::IoFuture,vec![SirExpr::Int(3)]),channel(),irq(),
        call(StdFn::IrqFuture,vec![irq()]),call(StdFn::BlackBox,vec![future()]),
        call(StdFn::SchedCancel,vec![future()]),call(StdFn::ChanClose,vec![channel()])] {
        bad(&program(vec![],vec![expr(value),ret()]));
    }
    for value in [
        call(StdFn::SchedFree,vec![future()]),
        call(StdFn::SchedFree,vec![call(StdFn::SchedCancel,vec![future()])]),
        call(StdFn::ChanFree,vec![channel()]),
        call(StdFn::ChanFree,vec![call(StdFn::ChanClose,vec![channel()])]),
        call(StdFn::IrqRelease,vec![irq()]),
    ] {good(&program(vec![],vec![expr(value),ret()]));}
}
#[test]
fn scheduler_and_channel_consumers_reject_wrong_handle_types(){
    let future=||call(StdFn::SchedSpawn,vec![SirExpr::Int(1),SirExpr::Int(7)]);
    let channel=||call(StdFn::ChanCreate,vec![]);
    for value in [call(StdFn::SchedFree,vec![SirExpr::Int(0)]),call(StdFn::ChanFree,vec![SirExpr::Int(0)]),
        call(StdFn::SchedFree,vec![channel()]),call(StdFn::ChanFree,vec![future()]),
        call(StdFn::SchedCancel,vec![channel()]),call(StdFn::ChanClose,vec![future()]),
        call(StdFn::SchedCancel,vec![call(StdFn::SchedCancel,vec![future()])]),
        call(StdFn::ChanClose,vec![call(StdFn::ChanClose,vec![channel()])])] {
        assert!(verify_program(&program(vec![],vec![expr(value),ret()])).is_err());
    }
}
#[test]
fn handle_transitions_preserve_the_logical_payload_type(){
    let future=|phase|Type::Future(Box::new(Type::int()),phase);
    let channel=|phase|Type::Chan(Box::new(Type::int()),phase);
    let mut p=program(vec![future(FuturePhase::Scheduled),future(FuturePhase::Cancelled)],vec![bind(1,call(StdFn::SchedCancel,vec![var(0)])),expr(call(StdFn::SchedFree,vec![var(1)])),ret()]);
    p.funcs[0].params.push(("f".into(),future(FuturePhase::Scheduled),0));good(&p);
    p.funcs[0].locals[1].ty=Type::Future(Box::new(Type::Bool),FuturePhase::Cancelled);assert!(verify_program(&p).is_err());
    let mut q=program(vec![channel(ChanPhase::Open),channel(ChanPhase::Closed)],vec![bind(1,call(StdFn::ChanClose,vec![var(0)])),expr(call(StdFn::ChanFree,vec![var(1)])),ret()]);
    q.funcs[0].params.push(("c".into(),channel(ChanPhase::Open),0));good(&q);
    q.funcs[0].locals[1].ty=Type::Chan(Box::new(Type::Bool),ChanPhase::Closed);assert!(verify_program(&q).is_err());
}
#[test]
fn scheduler_borrow_consumers_require_live_scheduled_integer_futures(){
    let live=Type::Future(Box::new(Type::int()),FuturePhase::Scheduled);
    let borrow=|slot|call(StdFn::SharedBorrow,vec![var(slot)]);
    let p=program(vec![live.clone(),live.clone()],vec![bind(0,call(StdFn::SchedSpawn,vec![SirExpr::Int(1),SirExpr::Int(7)])),bind(1,call(StdFn::SchedSpawn,vec![SirExpr::Int(2),SirExpr::Int(9)])),expr(call(StdFn::SchedPoll,vec![borrow(0)])),expr(call(StdFn::SchedValue,vec![borrow(0)])),expr(call(StdFn::SchedSelect2,vec![borrow(0),borrow(1)])),expr(call(StdFn::SchedSelect3,vec![borrow(0),borrow(1),borrow(0)])),expr(call(StdFn::SchedFree,vec![var(0)])),expr(call(StdFn::SchedFree,vec![var(1)])),ret()]);good(&p);
    for ty in [Type::Future(Box::new(Type::int()),FuturePhase::Pending),Type::Future(Box::new(Type::Bool),FuturePhase::Scheduled)]{
        let consumers=[
            (StdFn::SchedPoll,vec![borrow(0)]),
            (StdFn::SchedValue,vec![borrow(0)]),
            (StdFn::SchedSelect2,vec![borrow(0),borrow(0)]),
            (StdFn::SchedSelect3,vec![borrow(0),borrow(0),borrow(0)]),
        ];
        for (func,args) in consumers{
            let mut q=program(vec![ty.clone()],vec![expr(call(func,args)),expr(call(StdFn::SchedFree,vec![var(0)])),ret()]);q.funcs[0].params.push(("f".into(),ty.clone(),0));assert!(verify_program(&q).is_err(),"{func:?} accepted {ty:?}");
        }
    }
}
#[test]
fn channel_borrow_consumers_require_open_integer_channels(){
    let open=Type::Chan(Box::new(Type::int()),ChanPhase::Open);
    let borrow=|slot|call(StdFn::SharedBorrow,vec![var(slot)]);
    let p=program(vec![open.clone(),Type::Chan(Box::new(Type::int()),ChanPhase::Closed)],vec![bind(0,call(StdFn::ChanCreate,vec![])),expr(call(StdFn::ChanSend,vec![borrow(0),SirExpr::Int(42)])),expr(call(StdFn::ChanReceive,vec![borrow(0)])),bind(1,call(StdFn::ChanClose,vec![var(0)])),expr(call(StdFn::ChanFree,vec![var(1)])),ret()]);good(&p);
    let closed=Type::Chan(Box::new(Type::int()),ChanPhase::Closed);
    let mut q=program(vec![closed.clone()],vec![expr(call(StdFn::ChanReceive,vec![borrow(0)])),expr(call(StdFn::ChanFree,vec![var(0)])),ret()]);q.funcs[0].params.push(("c".into(),closed,0));assert!(verify_program(&q).is_err());
    let wrong=Type::Chan(Box::new(Type::Bool),ChanPhase::Open);
    let mut q=program(vec![wrong.clone()],vec![expr(call(StdFn::ChanReceive,vec![borrow(0)])),ret()]);q.funcs[0].params.push(("c".into(),wrong.clone(),0));assert!(verify_program(&q).is_err());
    let int_chan=Type::Chan(Box::new(Type::int()),ChanPhase::Open);
    let mut q=program(vec![int_chan.clone()],vec![expr(call(StdFn::ChanSend,vec![borrow(0),SirExpr::Bool(true)])),expr(call(StdFn::ChanFree,vec![var(0)])),ret()]);q.funcs[0].params.push(("c".into(),int_chan,0));assert!(verify_program(&q).is_err());
}
#[test]
fn cancelled_future_cannot_be_awaited_in_raw_sir(){
    let ty=Type::Future(Box::new(Type::int()),FuturePhase::Cancelled);
    let mut p=program(vec![ty.clone(),Type::int()],vec![bind(1,SirExpr::Await{future_slot:0}),expr(call(StdFn::PrintInt,vec![var(1)])),ret()]);p.funcs[0].params.push(("f".into(),ty,0));assert!(verify_program(&p).is_err());
}
#[test]
fn ordinary_helper_return_transfers_a_linear_future_handle(){
    let future=Type::Future(Box::new(Type::int()),FuturePhase::Scheduled);
    let mut relay=function("relay",vec![future.clone()],vec![SirStmt::Return(Some(var(0)))]);relay.params.push(("f".into(),future.clone(),0));relay.ret_ty=future.clone();
    let mut p=program(vec![future.clone(),future],vec![bind(0,call(StdFn::SchedSpawn,vec![SirExpr::Int(1),SirExpr::Int(7)])),bind(1,SirExpr::Call{func_name:"relay".into(),args:vec![var(0)]}),expr(call(StdFn::SchedFree,vec![var(1)])),ret()]);p.funcs.push(relay);good(&p);
}
#[test]
fn tail_reentry_transfers_ownership_into_fresh_parameter_state(){
    let mut p=program(vec![Type::OwnedBuf,Type::Bool],vec![SirStmt::If{cond:var(1),then_body:vec![free(0),ret()],else_body:vec![SirStmt::TailCallSelf{args:vec![var(0),SirExpr::Bool(true)]}]}]);
    p.funcs[0].params=vec![("b".into(),Type::OwnedBuf,0),("done".into(),Type::Bool,1)];good(&p);
}
#[test]
fn tail_edge_does_not_revive_a_borrow_after_moving_its_owner(){
    // Borrow argument evaluated BEFORE the owner move, so checking only the
    // argument's initial read would miss the subsequent invalidation.
    let mut p=program(vec![slice(),Type::OwnedBuf,Type::Bool,slice()],vec![bind(3,view(1)),SirStmt::TailCallSelf{args:vec![var(3),var(1),SirExpr::Bool(true)]}]);
    p.funcs[0].params=vec![("s".into(),slice(),0),("b".into(),Type::OwnedBuf,1),("done".into(),Type::Bool,2)];bad(&p);
}

#[test]
fn single_pass_matches_cfg_fixed_point_and_reference_generations(){
    // Empty diamond forces the general CFG solver without changing semantics.
    // Compare both paths against an independent live/borrow-generation model.
    for encoded in 0..256usize {
        let mut code=encoded;let mut live=true;let mut alias_valid=true;let mut valid=true;
        let mut body=vec![bind(0,alloc()),bind(1,view(0))];
        for _ in 0..4{match code%4{
            0=>{valid&=live;alias_valid=live;body.push(bind(1,view(0)));}
            1=>{valid&=live;live=false;alias_valid=false;body.push(free(0));}
            2=>{valid&=!live;live=true;body.push(bind(0,alloc()));}
            3=>{valid&=alias_valid;body.push(sum(1));}
            _=>unreachable!(),
        }code/=4;}
        if live{body.push(free(0));}body.push(ret());
        let q=program(vec![Type::OwnedBuf,slice()],body);let mut cfg=q.clone();
        cfg.funcs[0].body.insert(2,SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![],else_body:vec![]});
        let direct=verify_program(&q);let fixed=verify_program(&cfg);
        assert_eq!(direct.is_ok(),valid,"single pass trace {encoded}: {direct:?}");
        assert_eq!(fixed.is_ok(),valid,"CFG trace {encoded}: {fixed:?}");
    }
}

// ---------------------------------------------------------------------------
// P8 adversarial battery (source level, O0). Every shape carries an expected
// verdict. REJ means: rejected with code E0901 and a lifetime message.
// OK means: accepted. Controls (forwarding wrapper, disjoint ranges) are OK.
// ---------------------------------------------------------------------------
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
enum Want { Ok, Rej }

fn src_verdict(src:&str)->Result<(),String> {
    golda::compile_to_sir_with_tier(src,OptTier::O0).map(|_|())
}

fn p8_cases() -> Vec<(&'static str, Want, &'static str)> {
    vec![
        // ---- grow: resize consumes the owner; old loans die ----
        ("grow_resize_then_use_old_slice", Want::Rej, r#"
fn main() -> int {
    let mut st: [int; 1] = [0]
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    let n = try_resize_buf(b, 8, &mut st)
    return slice_sum(s)
}"#),
        ("grow_resize_then_reslice_new_ok", Want::Ok, r#"
fn main() -> int {
    let mut st: [int; 1] = [0]
    let b = alloc_buf(4)
    let n = try_resize_buf(b, 8, &mut st)
    let t: &[int] = slice_from_buf(n, 8)
    let v = slice_sum(t)
    free_buf(n)
    return v
}"#),
        ("grow_resize_then_use_consumed_owner", Want::Rej, r#"
fn main() -> int {
    let mut st: [int; 1] = [0]
    let b = alloc_buf(4)
    let n = try_resize_buf(b, 8, &mut st)
    let t: &[int] = slice_from_buf(b, 4)
    let v = slice_sum(t)
    free_buf(n)
    return v
}"#),
        ("grow_nested_subslice_after_resize_ok", Want::Ok, r#"
fn main() -> int {
    let mut st: [int; 1] = [0]
    let b = alloc_buf(4)
    let n = try_resize_buf(b, 8, &mut st)
    let t: &[int] = slice_from_buf(n, 8)
    let u: &[int] = t.slice(0, 4)
    let v = slice_sum(u)
    free_buf(n)
    return v
}"#),
        ("grow_subslice_taken_before_resize_then_use", Want::Rej, r#"
fn main() -> int {
    let mut st: [int; 1] = [0]
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    let u: &[int] = s.slice(0, 2)
    let n = try_resize_buf(b, 8, &mut st)
    let v = slice_sum(u)
    free_buf(n)
    return v
}"#),
        ("grow_reslice_of_old_view_after_resize", Want::Rej, r#"
fn main() -> int {
    let mut st: [int; 1] = [0]
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    let n = try_resize_buf(b, 8, &mut st)
    let u: &[int] = s.slice(0, 2)
    let v = slice_sum(u)
    free_buf(n)
    return v
}"#),
        // ---- free / remove ----
        ("free_then_use_slice", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    free_buf(b)
    return slice_sum(s)
}"#),
        ("free_then_use_subslice", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    let u: &[int] = s.slice(1, 3)
    free_buf(b)
    return slice_sum(u)
}"#),
        ("double_free", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    free_buf(b)
    free_buf(b)
    return 0
}"#),
        ("resize_then_free_old_owner", Want::Rej, r#"
fn main() -> int {
    let mut st: [int; 1] = [0]
    let b = alloc_buf(4)
    let n = try_resize_buf(b, 8, &mut st)
    free_buf(b)
    free_buf(n)
    return 0
}"#),
        ("free_then_rebind_then_old_view_rejected", Want::Rej, r#"
fn main() -> int {
    let mut b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    free_buf(b)
    b = alloc_buf(4)
    let v = slice_sum(s)
    free_buf(b)
    return v
}"#),
        // ---- escape: return, aggregate field, then free/use ----
        ("escape_return_view_of_local_owner", Want::Rej, r#"
fn view() -> &[int] {
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    return s
}
fn main() -> int { return slice_sum(view()) }"#),
        ("escape_struct_field_then_free_use", Want::Rej, r#"
struct View { data: &[int] }
fn main() -> int {
    let b = alloc_buf(4)
    let v = View { data: slice_from_buf(b, 4) }
    free_buf(b)
    return slice_sum(v.data)
}"#),
        ("escape_struct_returned_from_callee", Want::Rej, r#"
struct View { data: &[int] }
fn mk() -> View {
    let b = alloc_buf(4)
    let v = View { data: slice_from_buf(b, 4) }
    free_buf(b)
    return v
}
fn main() -> int {
    let v = mk()
    return slice_sum(v.data)
}"#),
        ("forwarding_wrapper_then_live_owner_ok", Want::Ok, r#"
fn fwd(s: &[int]) -> &[int] { return s }
fn main() -> int {
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    let t: &[int] = fwd(s)
    let v = slice_sum(t)
    free_buf(b)
    return v
}"#),
        ("forwarding_wrapper_then_free_use_rejected", Want::Rej, r#"
fn fwd(s: &[int]) -> &[int] { return s }
fn main() -> int {
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    let t: &[int] = fwd(s)
    free_buf(b)
    return slice_sum(t)
}"#),
        // ---- alias: mutable vs shared, joins, loops, disjoint ranges ----
        ("alias_mut_then_shared_overlap_rejected", Want::Rej, r#"
fn main() -> int {
    let mut a: [int; 4] = [1, 2, 3, 4]
    let m: &mut [int] = &mut a
    let s: &[int] = &a
    m[0] = 5
    return slice_sum(s)
}"#),
        ("alias_consume_one_join_branch_then_use", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    if buf_len(b) == 4 { free_buf(b) }
    return slice_sum(s)
}"#),
        ("alias_loop_carried_loan_across_reallocation", Want::Rej, r#"
fn main() -> int {
    let mut b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    let mut i = 0
    while i < 2 {
        free_buf(b)
        b = alloc_buf(4)
        i = i + 1
    }
    let v = slice_sum(s)
    free_buf(b)
    return v
}"#),
        ("alias_disjoint_constant_ranges_ok", Want::Ok, r#"
fn main() -> int {
    let mut a: [int; 4] = [1, 2, 3, 4]
    let m: &mut [int] = &mut a
    let x: &mut [int] = m.slice(0, 2)
    let y: &mut [int] = m.slice(2, 4)
    x[0] = 9
    y[0] = 8
    return 0
}"#),
        ("alias_unknown_overlap_fail_closed", Want::Rej, r#"
fn main() -> int {
    let mut a: [int; 4] = [1, 2, 3, 4]
    let k: int = @black_box(2)
    let m: &mut [int] = &mut a
    let x: &mut [int] = m.slice(0, k)
    let y: &mut [int] = m.slice(k, 4)
    x[0] = 9
    y[0] = 8
    return 0
}"#),
        // ---- cleanup: exactly once on every path ----
        ("cleanup_early_return_after_free_is_fine", Want::Ok, r#"
fn main() -> int {
    let b = alloc_buf(4)
    if buf_len(b) == 4 {
        free_buf(b)
        return 0
    }
    free_buf(b)
    return 1
}"#),
        ("cleanup_free_on_one_branch_then_use_after_join", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    if buf_len(b) == 4 { free_buf(b) }
    return buf_len(b)
}"#),
        ("cleanup_leak_on_exit_branch", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    if buf_len(b) == 4 { return 0 }
    free_buf(b)
    return 1
}"#),
        ("cleanup_each_branch_frees_once_ok", Want::Ok, r#"
fn main() -> int {
    let b = alloc_buf(4)
    if buf_len(b) == 4 { free_buf(b) } else { free_buf(b) }
    return 1
}"#),
        ("cleanup_join_free_after_both_branches_freed", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    if buf_len(b) == 4 { free_buf(b) } else { free_buf(b) }
    free_buf(b)
    return 1
}"#),
        ("cleanup_borrow_used_on_early_exit_after_free", Want::Rej, r#"
fn main() -> int {
    let b = alloc_buf(4)
    let s: &[int] = slice_from_buf(b, 4)
    if buf_len(b) == 4 {
        free_buf(b)
        return slice_sum(s)
    }
    free_buf(b)
    return 1
}"#),
    ]
}

#[test]
fn p8_adversarial_battery_matches_the_semantic_matrix() {
    let mut report = Vec::new();
    let mut mismatches = Vec::new();
    for (name, want, src) in p8_cases() {
        let got = src_verdict(src);
        let (actual, detail) = match &got {
            Ok(()) => (Want::Ok, "accepted".to_string()),
            Err(e) => {
                let first = e.lines().next().unwrap_or("").chars().take(120).collect::<String>();
                let is_lifetime = e.contains("E0901") && e.contains("lifetime");
                (Want::Rej, format!("rejected {}: {first}", if is_lifetime {"E0901 lifetime"} else {"OTHER CODE"}))
            }
        };
        report.push(format!("P8 {name}: want {want:?} got {actual:?} ({detail})"));
        let ok = match want {
            Want::Ok => got.is_ok(),
            Want::Rej => got.as_ref().err().is_some_and(|e| e.contains("E0901") && e.contains("lifetime")),
        };
        if !ok { mismatches.push(format!("{name}: want {want:?}, got {detail}")); }
    }
    for line in &report { println!("{line}"); }
    assert!(mismatches.is_empty(), "P8 verdicts wrong:\n{}", mismatches.join("\n"));
}
