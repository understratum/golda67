//! Resolved physical view descriptors. Identity, generation snapshot and byte
//! offset travel with extent/encoding/mutability through projection and repack.
//! Definite initializedness belongs to object-keyed sir_byte_masks facts, never
//! to an extent. Unknown erased ABI facts are NOT a pointer-validity certificate.
use crate::ast::Type;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Encoding { Integer(bool,u8), Float32, Float64, Bool, Bytes, Opaque, Conflict }
impl Encoding {
    pub(crate) fn of(t:&Type)->Self {match t {
        Type::Int(_)=>Self::Integer(true,64),Type::BitInt {signed,bits}=>Self::Integer(*signed,*bits),
        Type::F32=>Self::Float32,Type::Float(_)=>Self::Float64,Type::Bool=>Self::Bool,_=>Self::Opaque,
    }}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct Descriptor {
    /// Resolved object set and generation snapshot. Byte masks live on the
    /// objects, not the view: aliases cannot initialize one another's neighbours.
    pub object:u128, pub offset:Option<u64>, pub generation:Option<usize>,
    /// Remaining accessible logical bytes, excluding frame/header padding.
    /// Extent is NOT proof that these bytes have been initialized.
    pub bytes:Option<u64>, pub len:Option<u64>, pub stride:Option<u8>,
    pub encoding:Encoding, pub writable:bool,
    /// Identity of this descriptor's current length snapshot, not a numeric IR annotation.
    pub token:Option<usize>,
}
// Compact, best-effort identity for a known local region start. This is
// diagnostic only; a zero component means unknown, never a safety proof.
pub(crate) fn region_identity(d:Option<Descriptor>)->u16 {
    d.map_or(0,|d|{
        if d.object==1 || d.object.count_ones()!=1 {return 0;}
        let object=(d.object.trailing_zeros()+1) as u16;
        let offset=d.offset.and_then(|bytes|if bytes%8==0 && bytes/8<255 {Some((bytes/8+1) as u16)}else{None}).unwrap_or(0);
        object|(offset<<8)
    })
}
pub(crate) fn different_regions(ticket:u16,region:u16)->bool {
    let object=ticket&255;let other=region&255;let offset=ticket>>8;let other_offset=region>>8;
    object!=0 && other!=0 && (object!=other || (offset!=0 && other_offset!=0 && offset!=other_offset))
}
pub(crate) fn region_ticket_call(name:&str)->bool {
    matches!(name,"__std_mem_pool_runtime_region_free"|"__std_mem_pool_runtime_region_free_clear"|"__std_mem_pool_runtime_region_size"|"__std_mem_pool_runtime_region_read_or"|"__std_mem_pool_runtime_region_write"|"__std_mem_pool_runtime_region_resize")
}
// Diagnostic only: unknown ranges are not considered disjoint or proven to
// overlap. These functions do not certify exclusive access or provenance.
pub(crate) fn is_pool_write(name:&str)->bool {
    matches!(name,"__std_mem_pool_runtime_pool_write" | "__std_mem_pool_runtime_arena_write" |
        "__std_heap_ticket_pool_write" | "__std_heap_buddy_pool_write" |
        "__std_heap_ticket_arena_write" | "__std_heap_freelist_write")
}
// At a direct pool call, reject uncertain ranges on the same known local
// object. This is intentionally stricter than the replay diagnostic because
// independently-projected regions lose symbolic partition relationships.
pub(crate) fn local_ranges_may_overlap(a:Descriptor,b:Descriptor)->bool {
    if a.object!=b.object || a.object.count_ones()!=1 || a.object==1 {return false;}
    // `bytes` is a joined minimum capacity, not an exact extent. A branch
    // merge can have bytes=0 while the actual slice is nonempty. Only an
    // exact logical length and stride establish a disjoint range.
    if a.len==Some(0) || b.len==Some(0) {return false;}
    let extent=|d:Descriptor|d.len.zip(d.stride).and_then(|(n,w)|n.checked_mul(u64::from(w)));
    if let (Some(x),Some(n),Some(y),Some(m))=(a.offset,extent(a),b.offset,extent(b)) {
        return !x.checked_add(n).zip(y.checked_add(m)).is_some_and(|(xe,ye)|xe<=y || ye<=x);
    }
    true
}
pub(crate) fn concrete_overlap(a:Descriptor,b:Descriptor)->bool {
    if a.object!=b.object || a.object.count_ones()!=1 || a.object==1 {return false;}
    if let (Some(start),Some(n),Some(other),Some(m))=(a.offset,a.bytes,b.offset,b.bytes) {
        return n!=0 && m!=0 && start.checked_add(n).zip(other.checked_add(m))
            .is_some_and(|(end,other_end)|start<other_end && other<end);
    }
    false
}
impl Descriptor {
    pub(crate) fn repack(self,len:Option<i64>,token:Option<usize>,fresh:usize)->Result<Self,&'static str> {
        if self.encoding==Encoding::Conflict {return Err("conflicting pointer descriptor encodings at CFG merge");}
        let count=match len {
            Some(n)=>Some(u64::try_from(n).map_err(|_|"negative descriptor length")?),
            None if self.token.is_some()&&token==self.token=>self.len,
            None=>return Err("descriptor length is neither bounded nor the matching length snapshot"),
        };
        if let Some(count)=count {
            // Erased heap views reserve at most a qword per element at creation.
            let width=u64::from(self.stride.unwrap_or(8));
            let bytes=count.checked_mul(width).ok_or("descriptor byte extent overflow")?;
            if bytes!=0 && self.bytes.map_or_else(||self.len.map_or(true,|bound|count>bound),|cap|bytes>cap) {
                return Err("descriptor length exceeds initialized byte extent");
            }
            Ok(Self {bytes:Some(bytes),len:Some(count),token:Some(fresh),..self})
        }else{Ok(Self {token:Some(fresh),..self})}
    }
    pub(crate) fn offset(self,offset:i64)->Result<Self,&'static str> {
        let offset=u64::try_from(offset).map_err(|_|"descriptor offset precedes its object")?;
        let bytes=self.bytes.ok_or("descriptor offset has no proven byte extent")?;
        if offset>bytes {return Err("descriptor offset exceeds its object");}
        let stride=u64::from(self.stride.unwrap_or(8));
        if offset%stride!=0 {return Err("descriptor offset violates element alignment");}
        Ok(Self {offset:self.offset.and_then(|base|base.checked_add(offset)),bytes:Some(bytes-offset),len:self.len.map(|n|n.saturating_sub(offset/stride)),token:None,..self})
    }
    pub(crate) fn merge(self,b:Self)->Option<Self> {
        let compatible=self.stride==b.stride&&self.encoding==b.encoding;
        let (stride,encoding)=if self.bytes==Some(0)&&self.len==Some(0){(b.stride,b.encoding)}else if b.bytes==Some(0)&&b.len==Some(0){(self.stride,self.encoding)}else if compatible{(self.stride,self.encoding)}else{(None,Encoding::Conflict)};
        Some(Self {
            object:self.object|b.object,
            offset:if self.offset==b.offset{self.offset}else{None},
            generation:if self.generation==b.generation{self.generation}else{None},
            bytes:self.bytes.zip(b.bytes).map(|(a,b)|a.min(b)),
            len:if self.len==b.len {self.len}else{None},
            stride,encoding,writable:self.writable&&b.writable,
            token:if self.token==b.token {self.token}else{None},
        })
    }
    pub(crate) fn access(self,width:u8,write:bool)->Result<(),&'static str> {
        if self.encoding==Encoding::Conflict {return Err("conflicting pointer descriptor encodings at CFG merge");}
        if write&&!self.writable {return Err("write through a readonly descriptor");}
        if self.stride.is_some_and(|stride|stride!=width) {return Err("access stride disagrees with pointer descriptor");}
        if let (Some(len),Some(bytes))=(self.len,self.bytes) {
            if len.checked_mul(u64::from(width)).map_or(true,|n|n>bytes) {return Err("access exceeds initialized byte extent");}
        }
        Ok(())
    }
    pub(crate) fn load(self,width:u8,signed:bool,bits:u8,float32:bool,sum:bool)->Result<(),&'static str> {
        self.access(width,false)?;
        match self.encoding {
            Encoding::Integer(s,b) if s!=signed||b!=bits||float32=>Err("load encoding disagrees with pointer descriptor"),
            Encoding::Float32 if !float32||sum=>Err("load encoding disagrees with pointer descriptor"),
            Encoding::Float64|Encoding::Bool|Encoding::Bytes if float32||sum=>Err("load encoding disagrees with pointer descriptor"),
            _=>Ok(()),
        }
    }
    pub(crate) fn store(self,width:u8,float32:bool)->Result<(),&'static str> {
        self.access(width,true)?;
        if self.encoding!=Encoding::Opaque && (self.encoding==Encoding::Float32)!=float32 {
            return Err("store encoding disagrees with pointer descriptor");
        }
        Ok(())
    }
    pub(crate) fn subslice(self,start:Option<i64>,end:Option<i64>,fresh:usize)->Self {
        if let (Some(len),Some(start),Some(end))=(self.len,start,end) {
            let start=(start.max(0) as u64).min(len);let end=(end.max(0) as u64).max(start).min(len);
            let len=end-start;
            Self {offset:self.offset.and_then(|base|(start as u64).checked_mul(u64::from(self.stride.unwrap_or(8))).and_then(|n|base.checked_add(n))),len:Some(len),bytes:len.checked_mul(u64::from(self.stride.unwrap_or(8))),token:Some(fresh),..self}
        }else{Self {offset:None,len:None,bytes:None,token:Some(fresh),..self}}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proven_overlap_matches_independent_occupied_bytes() {
        let d=Descriptor {object:2,offset:Some(0),generation:None,bytes:Some(0),len:None,stride:Some(1),encoding:Encoding::Bytes,writable:true,token:None};
        for a in 0..9u64 {for n in 0..9u64 {for b in 0..9u64 {for m in 0..9u64 {
            let left=Descriptor {offset:Some(a),bytes:Some(n),..d};
            let right=Descriptor {offset:Some(b),bytes:Some(m),..d};
            let expected=(a..a+n).any(|x|(b..b+m).contains(&x));
            assert_eq!(concrete_overlap(left,right),expected,"{a} {n} {b} {m}");
            assert_eq!(concrete_overlap(right,left),expected);
            let exact_left=Descriptor {len:Some(n),..left};
            let exact_right=Descriptor {len:Some(m),..right};
            assert_eq!(local_ranges_may_overlap(exact_left,exact_right),expected,"exact {a} {n} {b} {m}");
        }}}}
        let left=Descriptor {bytes:Some(4),..d};
        assert!(!concrete_overlap(left,Descriptor {offset:None,..left}));
        let exact=Descriptor {len:Some(4),..left};
        assert!(local_ranges_may_overlap(exact,Descriptor {offset:None,..exact}));
        assert!(!local_ranges_may_overlap(exact,Descriptor {len:Some(0),offset:None,..exact}));
        assert!(!local_ranges_may_overlap(exact,Descriptor {offset:Some(4),..exact}));
        assert!(local_ranges_may_overlap(exact,Descriptor {offset:Some(3),..exact}));
        assert!(local_ranges_may_overlap(exact,Descriptor {offset:Some(4),len:None,bytes:Some(0),..exact}));
        let empty=Descriptor {offset:Some(4),len:Some(0),bytes:Some(0),..exact};
        let nonempty=Descriptor {offset:Some(4),len:Some(4),bytes:Some(4),..exact};
        let merged=empty.merge(nonempty).unwrap();
        assert_eq!(merged.bytes,Some(0));assert_eq!(merged.len,None);
        assert!(local_ranges_may_overlap(exact,merged));
        assert!(!concrete_overlap(left,Descriptor {bytes:None,..left}));
        assert!(!concrete_overlap(left,Descriptor {object:1,..left}));
        assert!(!concrete_overlap(left,Descriptor {object:6,..left}));
        assert!(!concrete_overlap(Descriptor {offset:Some(u64::MAX),..left},left));
    }
    #[test]
    fn repack_and_subslice_match_independent_byte_ranges() {
        // 4 widths * 9 extents * 15 starts * 15 ends * 12 lengths.
        for width in [1,2,4,8] {for count in 0..=8 {for start in -3i64..12 {for end in -3i64..12 {
            let d=Descriptor {object:0,offset:Some(0),generation:None,bytes:Some(count*width),len:Some(count),stride:Some(width as u8),encoding:Encoding::Bytes,writable:true,token:Some(0)};
            let sub=d.subslice(Some(start),Some(end),1);
            let mut selected=Vec::new();
            // Separate element-index model of the backend's clamping rule.
            let lo=start.max(0).min(count as i64);let hi=end.max(lo).min(count as i64);
            for index in 0..count as i64 {if index>=lo&&index<hi {for byte in 0..width {selected.push(index as u64*width+byte);}}}
            assert_eq!(sub.bytes,Some(selected.len() as u64));
            for len in -1..11 {assert_eq!(sub.repack(Some(len),None,2).is_ok(),len>=0&&(len as u64)*width<=selected.len() as u64);}
        }}}}
    }
    #[test]
    fn overflowing_unknown_or_mismatched_extents_never_become_proof() {
        let d=Descriptor {object:0,offset:Some(0),generation:None,bytes:None,len:None,stride:Some(8),encoding:Encoding::Bytes,writable:false,token:Some(7)};
        assert!(d.repack(Some(i64::MAX),None,8).is_err());assert!(d.repack(None,Some(6),8).is_err());
        assert!(d.repack(None,Some(7),8).is_ok());assert!(d.repack(Some(0),None,8).is_ok());
        assert!(d.access(8,true).is_err());assert!(d.access(4,false).is_err());
        let unrelated=Descriptor {token:Some(8),..d};let merged=d.merge(unrelated).unwrap();
        assert_eq!(merged.token,None);assert!(merged.repack(None,None,9).is_err());
    }
    #[test]
    fn remapping_views_preserves_identity_generation_and_absolute_offset(){
        let d=Descriptor {object:2,offset:Some(0),generation:Some(17),bytes:Some(24),len:Some(6),stride:Some(4),encoding:Encoding::Integer(true,32),writable:true,token:Some(8)};
        let s=d.subslice(Some(2),Some(5),9).offset(4).unwrap().repack(Some(1),None,10).unwrap();
        assert_eq!((s.object,s.generation,s.offset,s.bytes),(2,Some(17),Some(12),Some(4)));
        let other=Descriptor {object:4,generation:Some(18),offset:Some(4),..d};
        let merged=d.merge(other).unwrap();assert_eq!(merged.object,6);assert_eq!(merged.generation,None);assert_eq!(merged.offset,None);
        assert_eq!(merged.repack(Some(1),None,11).unwrap().object,6);
    }

}
