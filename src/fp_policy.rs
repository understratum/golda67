//! Host-side definitions for deterministic FP selection/rounding intrinsics.
//! The machine emitter implements these independently. Oracle engines must not
//! call this module: agreement on a helper is not independent cross-checking.
use crate::stdlib::StdFn;
pub(crate) fn minmax(a:u64,b:u64,minimum:bool)->u64{
    let (x,y)=(f64::from_bits(a),f64::from_bits(b));
    if x.is_nan(){return if y.is_nan(){a|(1u64<<51)}else{b};}
    if y.is_nan(){return a;}
    if x==y{return if minimum{a|b}else{a&b};}
    if (x<y)==minimum{a}else{b}
}
pub(crate) fn round(bits:u64,op:StdFn)->u64{
    // Large finite values are already integral. Infinity and NaN are identity
    // projections, preserving even signalling payload bits (no FP arithmetic).
    if bits&0x7fff_ffff_ffff_ffff>=0x4330_0000_0000_0000{return bits;}
    let x=f64::from_bits(bits);
    match op{StdFn::Ffloor=>x.floor(),StdFn::Fceil=>x.ceil(),StdFn::Ftrunc=>x.trunc(),StdFn::Fround=>x.round_ties_even(),_=>unreachable!()}.to_bits()
}
