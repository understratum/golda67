#![forbid(unsafe_code)]
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
const SOURCE:&str=include_str!("allocator_policy.gld");
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];

#[test]
fn pass_through_functions_and_structures_and_preserve_owner_on_error() {
    for tier in TIERS {
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64] {
            let art=golda::compile_source_with_options(SOURCE,target,CpuFeatures::baseline(),tier,None)
                .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
            golda::sir_verify::verify_program(&art.program).unwrap();
            golda::sir_verify::verify_target(&art.program,target).unwrap();
            #[cfg(all(target_os="linux",target_arch="x86_64"))]
            if target==TargetOs::LinuxX86_64 {
                use std::{fs,os::unix::fs::PermissionsExt,process::Command};
                let path=std::env::temp_dir().join(format!("golda-allocator-policy-{}-{tier:?}",std::process::id()));
                fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
                let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
                assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
            }
        }
        let err=golda::compile_source_with_options(SOURCE,TargetOs::BareMetalX86_64,CpuFeatures::baseline(),tier,None).err().expect("no OS allocator on bare metal");
        assert_eq!(err.code,"E0902");
    }
}

#[test]
fn resize_does_not_allow_use_after_move_and_policies_do_not_disable_purity() {
    let invalid=[
        "fn main()->int{let a=std.mem.system_allocator()\nlet mut s:[int;1]=[0]\nlet b=std.mem.allocate(a,1,&mut s)\nlet c=std.mem.resize(a,b,2,&mut s)\nlet n=buf_len(b)\nfree_buf(c)\nreturn n}",
        "fn main()->int{let a=std.mem.system_allocator()\nlet b=alloc_buf(3)\nlet status:&mut[int]=buf_slice(b,3)\nlet c=std.mem.resize(a,b,4,status)\nfree_buf(c)\nreturn 0}",
        "fn main()->int{let a=std.mem.system_allocator()\nlet mut s:[int;1]=[0]\nlet b=std.mem.allocate(a,3,&mut s)\nlet view:&[int]=slice_from_buf(b,3)\nlet c=std.mem.resize(a,b,4,&mut s)\nlet n=slice_sum(view)\nfree_buf(c)\nreturn n}",
        "pure fn f()->int {let a=std.mem.system_allocator()\nlet mut s:[int;1]=[0]\nlet b=std.mem.allocate(a,1,&mut s)\nfree_buf(b)\nreturn 0}\nfn main()->int{return f()}",
    ];
    for tier in TIERS {for src in invalid {
        assert!(golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).is_err(),"accepted invalid program at {tier:?}");
    }}
}

#[test]
fn allocator_policy_alone_is_available_freestanding() {
    let src="struct Client {a: std.mem.Allocator}\nfn main()->int {let a=std.mem.limited_allocator(7)\nlet c=new Client {a:a}\nif std.mem.allocator_valid(c.a) {return std.mem.allocator_limit(c.a)-7}\nreturn 1}";
    for tier in TIERS {
        let art=golda::compile_source_with_options(src,TargetOs::BareMetalX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        golda::sir_verify::verify_target(&art.program,TargetOs::BareMetalX86_64).unwrap();
    }
}

#[test]
fn word_arena_checks_bounds_overflow_and_preserves_state_on_failure() {
    let src=include_str!("word_arena.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-word-arena-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn fixed_pool_checks_corruption_double_release_and_exhaustion() {
    let src=include_str!("word_pool.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-word-pool-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn checked_ticket_pool_rejects_stale_tickets_and_overflow_without_writes() {
    let src=include_str!("ticket_pool.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-ticket-pool-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn ticket_pool_matches_independent_operation_model() {
    use std::{fs,os::unix::fs::PermissionsExt,process::Command};
    let mut src=String::from("fn main()->int {\nlet mut state:[int;10]=[0;10]\nlet mut data:[int;8]=[0;8]\nassert(std.heap.ticket_pool_init(&mut state,2,4)==0)\n");
    let mut live=[false;4];let mut generation=[0i64;4];let mut payload=[0i64;8];
    let mut issued=vec![0i64];let mut seed=0x8b27f321u64;
    for step in 0..100 {
        seed=seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        match (seed>>32)%4 {
            0=>{
                let expected=if let Some(i)=(0..4).find(|&i|!live[i]) {live[i]=true;generation[i]+=1;let ticket=generation[i]*4+i as i64;issued.push(ticket);ticket}else{-12};
                src+=&format!("assert(std.heap.ticket_pool_alloc(&mut state)=={expected})\n");
            },
            op=>{
                let ticket=issued[(seed as usize)%issued.len()];let slot=(ticket%4) as usize;let gen=ticket/4;
                let valid=gen>0&&live[slot]&&generation[slot]==gen;
                match op {
                    1=>{let expected=if valid{live[slot]=false;0}else{-2};src+=&format!("assert(std.heap.ticket_pool_free(&mut state,black_box({ticket}))=={expected})\n");},
                    2=>{let index=(seed as usize>>8)%3;let value=step as i64+19;let expected=if valid&&index<2{payload[slot*2+index]=value;0}else{-22};src+=&format!("assert(std.heap.ticket_pool_write(&state,&mut data,black_box({ticket}),{index},{value})=={expected})\n");},
                    _=>{let index=(seed as usize>>8)%3;let expected=if valid&&index<2{payload[slot*2+index]}else{-99};src+=&format!("assert(std.heap.ticket_pool_read_or(&state,&data,black_box({ticket}),{index},-99)=={expected})\n");},
                }
            }
        }
    }
    src+="return 0 }";
    for tier in [OptTier::O0,OptTier::O3] {
        let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        let path=std::env::temp_dir().join(format!("golda-pool-model-{}-{tier:?}",std::process::id()));
        fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
        assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn buddy_pool_split_coalesce_stale_and_overflow() {
    let src=include_str!("buddy_pool.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-buddy-pool-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn buddy_pool_repeated_full_occupancy_preserves_live_blocks() {
    use std::{fs,os::unix::fs::PermissionsExt,process::Command};
    let mut src=String::from("fn main()->int {\nlet mut state:[int;31]=[0;31]\nlet mut data:[int;8]=[0;8]\nassert(std.heap.buddy_pool_init(&mut state,8)==0)\n");
    for round in 0..2 {
        for i in 0..8 {
            let value=round*100+i+10;
            src+=&format!("let t{round}_{i}=std.heap.buddy_pool_alloc(&mut state,black_box(1))\nassert(t{round}_{i}>=0)\nassert(std.heap.buddy_pool_write(&state,&mut data,t{round}_{i},0,{value})==0)\n");
            for j in 0..=i {let expected=round*100+j+10;src+=&format!("assert(std.heap.buddy_pool_read_or(&state,&data,t{round}_{j},0,-1)=={expected})\n");}
        }
        src+="assert(std.heap.buddy_pool_alloc(&mut state,1)==-12)\n";
        for i in [3,0,6,1,7,2,5,4] {
            src+=&format!("assert(std.heap.buddy_pool_free(&mut state,t{round}_{i})==0)\nassert(std.heap.buddy_pool_read_or(&state,&data,t{round}_{i},0,-1)==-1)\n");
        }
        src+=&format!("let full{round}=std.heap.buddy_pool_alloc(&mut state,black_box(8))\nassert(full{round}>=0)\nassert(std.heap.buddy_pool_free(&mut state,full{round})==0)\n");
    }
    src+="return 0 }";
    for tier in [OptTier::O0,OptTier::O3] {
        let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        let path=std::env::temp_dir().join(format!("golda-buddy-model-{}-{tier:?}",std::process::id()));
        fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
        assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn caller_owned_allocators_share_dispatch_across_function_and_struct_boundaries() {
    let src=include_str!("allocator_pool_dispatch.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-pool-dispatch-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn ticket_arena_reset_alignment_and_checked_dispatch() {
    let src=include_str!("ticket_arena.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-ticket-arena-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn ticket_arena_matches_independent_bump_model() {
    use std::{fs,os::unix::fs::PermissionsExt,process::Command};
    let mut src=String::from("fn main()->int{\nlet mut s:[int;19]=[0;19]\nlet data:[int;32]=[0;32]\nassert(std.heap.ticket_arena_init(&mut s,32,4)==0)\n");
    let mut cursor=0usize;
    let mut generations=[0usize;4];
    let mut used=0usize;
    for round in 0..5 {
        for (n,align) in [(3usize,1usize),(4,4),(2,8),(1,1)] {
            let start=cursor.div_ceil(align)*align;
            let slot=used;
            generations[slot]+=1;
            let ticket=generations[slot]*4+slot;
            cursor=start+n; used+=1;
            src+=&format!("assert(std.heap.ticket_arena_alloc(&mut s,black_box({n}),black_box({align}))=={ticket})\nassert(s[1]=={cursor} and s[{}]=={start} and s[{}]=={n})\n",3+slot*4,4+slot*4);
        }
        src+="assert(std.heap.ticket_arena_alloc(&mut s,1,1)==-12)\nassert(std.heap.ticket_arena_reset(&mut s)==0)\n";
        for slot in 0..4 {let ticket=generations[slot]*4+slot;src+=&format!("assert(std.heap.ticket_arena_read_or(&s,&data,{ticket},0,-1)==-1)\n");}
        cursor=0; used=0;
        let _=round;
    }
    src+="return 0}";
    for tier in [OptTier::O0,OptTier::O3] {
        let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        let path=std::env::temp_dir().join(format!("golda-arena-model-{}-{tier:?}",std::process::id()));
        fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
        let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
        assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn single_storage_region_uses_common_dispatch_and_isolates_metadata() {
    let src=include_str!("allocator_region.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-region-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn first_fit_freelist_fragmentation_and_arbitrary_free() {
    let src=include_str!("freelist.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-freelist-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn region_resize_preserves_old_allocation_on_failure_and_copies_on_move() {
    let src=include_str!("allocator_resize.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-region-resize-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn buddy_resize_promotion_fallback_and_failure_are_transactional() {
    let src=include_str!("buddy_resize.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-buddy-resize-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn all_region_strategies_report_space_and_reset_without_reviving_tickets() {
    let src=include_str!("allocator_reset.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-region-reset-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn region_zeroed_clears_reused_capacity_without_disturbing_live_neighbors() {
    let src=include_str!("allocator_zeroed.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-region-zeroed-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[test]
fn cleared_region_release_wipes_full_block_and_preserves_failed_release() {
    let src=include_str!("allocator_clear.gld");
    for tier in TIERS {for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64] {
        let art=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None)
            .unwrap_or_else(|e|panic!("{target:?} {tier:?}: {} {}",e.code,e.title));
        golda::sir_verify::verify_program(&art.program).unwrap();
        golda::sir_verify::verify_target(&art.program,target).unwrap();
        #[cfg(all(target_os="linux",target_arch="x86_64"))]
        if target==TargetOs::LinuxX86_64 {
            use std::{fs,os::unix::fs::PermissionsExt,process::Command};
            let path=std::env::temp_dir().join(format!("golda-region-clear-{}-{tier:?}",std::process::id()));
            fs::write(&path,&art.bytes).unwrap();fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
            let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))).unwrap();let _=fs::remove_file(&path);
            assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));
        }
    }}
}

#[path = "support/spawn.rs"]
mod spawn;
