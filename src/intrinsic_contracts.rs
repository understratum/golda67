//! Exhaustive ABI arity contracts. Source-level overloads are resolved before
//! SIR; print SIR contains tag/value pairs, not source argument lists.
use crate::stdlib::StdFn;
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Arity { Exact(usize), OneOf(usize,usize), Variadic, TaggedPairs }
impl Arity {
    pub fn accepts(self,n:usize)->bool {
        match self { Self::Exact(k)=>n==k,Self::OneOf(a,b)=>n==a||n==b,Self::Variadic=>true,Self::TaggedPairs=>n%2==0 }
    }
}
impl StdFn {
    pub fn sir_arity(self)->Arity {
        use StdFn::*;
        match self {
            SretBorrow | SharedBorrow | SharedRead {..} | DropEmptyMappedPages | ScopedWordLoad => Arity::Exact(1),
            HostGetcwd | HostUname | HostGetcpu | HostSysinfo | HostTimes | HostIdentity | HostSigpending | HostSigsuspend => Arity::Exact(1),
            ScopedExecute {..} | ScopedRun {..} | ScopedWordCreate | ScopedWordDrop | ScopedWordStore | ScopedWordWait | ScopedWordWake => Arity::Exact(2),
            ScopedWordCas => Arity::Exact(3),
            HostSocketConnect6 | HostSocketMulticast | HostSocketBind6 | HostSocketSendTo | HostSocketRecvFrom => Arity::Exact(5),
            HostPread | HostPwrite => Arity::Exact(5),
            HostPreadv2 | HostPwritev2 | HostSplice | HostUtimes | HostOpenat2 => Arity::Exact(5),
            HostFutimesat => Arity::Exact(6),
            HostPreadv | HostPwritev => Arity::Exact(4),
            HostTee | Msync | Mincore | HostUtimensat | HostRunAt | FutexWaitv => Arity::Exact(4),
            HostVmsplice | Mlock | Munlock | HostSetpriority | HostSetrlimit | HostReadahead | HostUtime | FutexWake => Arity::Exact(3),
            HostReadv2 | HostWritev2 | HostInotifyAdd | HostXattrGet | HostEpollWait | HostReadlink | HostSymlink | HostXattrPathGet | HostXattrLpathGet | HostFstatat => Arity::Exact(3),
            HostXattrSet | HostEpollCtl | HostEpollPwait | HostTimerfdSettime | HostXattrPathSet | HostXattrLpathSet | HostSocketSendMsg | HostSocketRecvMsg | HostSocketSendMmsg | HostSocketRecvMmsg | Mlock2 | HostStatx | HostFaccessat | HostFaccessat2 | HostFchmodat => Arity::Exact(4),
            HostFdDup3 | SretStore {..} | HostXattrList | HostGetrandom | HostSchedGetparam | HostSchedRrGetInterval | HostSchedGetattr | HostCapget | HostGetpriority | HostIoprioGet | HostFlock | HostClockRes | HostClockSleep | HostResIds | HostGroups | HostRlimit | HostRusage | HostSessionQuery | HostXattrRemove | HostInotifyRemove | HostTimerfdCreate | HostTimerfdGettime | HostMemfdAddSeal | HostSocketListen | HostSocketShutdown | HostSocketNonblocking | HostEventfdOpen | HostPidfdSendSignal | HostXattrPathRemove | HostXattrLpathRemove | HostXattrPathList | HostXattrLpathList | HostAccess | HostStatfs | HostFstatfs | HostFchmod | HostTruncatePath | HostSignalfd | HostPselect | HostSchedSetparam | HostSchedSetaffinity | HostSchedSetattr => Arity::Exact(2), EmptyBuf | HostSocketPair | HostEnvCount | HostArgCount | ClockNs | Rdtsc | Fence | SpinLoopHint | GetPid | LinuxOsFileGuard | HostGroupsCount | HostSetsid | HostSchedYield => Arity::Exact(0),
            MapPages | UnmapPages | HostSignal | HostRenameNew | HostClockRead | HostFstat | HostSocketLocal | HostSocketPeer | HostTruncate | HostLstat | HostMkdir | HostRemove | HostRename | HostReadDir | HostChmod | HostOpen | HostWriteByte | Min | Max | Pow | Gcd | Lcm | DivCeil | Binom | WrappingAdd | WrappingMul | SaturatingAdd | SaturatingSub | Rotl | Rotr | BitGet | BitSet | BitClear | BitToggle | PackU32 | DotProduct | ArrayContains | ArrayCount | BinarySearch | StrEq | StrStartsWith | StrEndsWith | StrContains | StrFind | StrByteAt | StrCountByte | SiphashRound | ConstantTimeEq | XorCipher64 | PrintJsonKvInt | PrintJsonKvStr | WriteFile | AssertEq | AssertNe | SwissMatchMask | EytzingerSearch | SliceFromBuf | SliceGet { .. } | Fmin | Fmax | Copysign | AtomicLoad | StrEqIgnoreCase | FatPtrMake | MulHi64 | UMulHi64 | IrqEnable | IrqDisable | HostSetpgid | HostPidfdGetfd => Arity::Exact(2),
            TryResizeBuf | HostSeek | HostPollOne | HostPollMany | HostSocketConnect | HostSocketBind | HostSocketOption | HostSocketTimeout | HostSocketMulticastInterface | Clamp | DivOr | ModOr | ModPow | Lerp | GetOr | ChaChaQuarter | RandRange | Fma | SliceSet { .. } | AtomicStore | AtomicFetchAdd | StrSlice | SliceSubslice { .. } | DmaRead | DmaWrite | HostFchown | HostLchown | HostMkdirat | HostSigProcmask | HostSigtimedwait | HostSigqueue | HostTgkill | HostSchedSetscheduler => Arity::Exact(3),
            HostSocketIpOption | HostRead | HostWrite | HostSocketSend | HostSocketRecv | AtomicCas | MmioRead | MmioWrite | BufFill | HostFallocate | HostFadvise64 | HostSyncFileRange | HostSendfile | HostEpollPwait2 | HostTgSigqueue | HostWaitid => Arity::Exact(4),
            BufRead | BufWrite | MappedWrite | ProtectPages => Arity::Exact(3),
            SliceFromArray | MappedRead | AdvisePages => Arity::Exact(2),
            StrParseInt => Arity::OneOf(1,2),
            Wyhash64 => Arity::OneOf(1,2),
            HostRun | BufCopy | HostLinkat | HostCopyFileRange | HostFchownat => Arity::Exact(5),
            Print | Println | Eprintln => Arity::TaggedPairs,
            HostInotifyOpen | HostEpollOpen | HostSyncfs | HostNanosleep | HostMembarrier | HostMemfdCreate | HostFdPipe | HostFdDup | HostFdSync | HostFdDataSync | HostMemfdGetSeals | HostCreateNew | HostSocketOpen | HostSocketOpen6 | HostSocketError | HostSocketDisconnect | HostSocketAccept | HostPidfdOpen | HostSchedGetscheduler | HostSchedGetPriorityMin | HostSchedGetPriorityMax | BytesAsStr | HostEnvAt | HostOpenDir | HostArgAt | HostReadByte | HostClose | PrintInt | PrintHex | PrintBool | Abs | Isqrt | Fib | Factorial | IsPrime | SinFixed | CosFixed | Popcnt | Clz | Ctz | Bswap | ReverseBits | Parity | IsPowerOfTwo | NextPow2 | UnpackLo | UnpackHi | Len | ArraySum | ArrayMin | ArrayMax | ArraySort | ArrayReverse | AllocBuf | BufLen | FreeBuf | MappedLen | StrLen | StrIsAscii | Fnv1a64 | Splitmix64 | Crc32Int | Crc32c | RandNext | HexNibble | Base64EncodedLen | BlackBox | Exit | Assert | Fsqrt | RsqrtFast | FloatToBits | BitsToFloat | IntToFloat | FloatToInt | Utf8IsValid | StrParseFloat | SliceLen | SliceSum { .. } | Fabs | Ffloor | Fceil | Ftrunc | Fround | FileExists | FileSize | StrTrim | StrHash64 | FatPtrRawPtr | FatPtrRawLen | DeviceClaim | DeviceRelease | DmaAlloc | DmaSubmit | DmaComplete | DmaFree | IrqClaim | IrqRelease | IrqAck | IrqPending => Arity::Exact(1),
            // Phase-2 deterministic cooperative scheduler (`std.sched`)
            SchedSpawn => Arity::Exact(2),
            SchedPoll | SchedValue | SchedFree | SchedCancel => Arity::Exact(1),
            SchedYield | SchedRun | ChanCreate => Arity::Exact(0),
            SchedSelect2 | ChanSend => Arity::Exact(2),
            SchedSelect3 => Arity::Exact(3),
            ChanReceive | ChanClose | ChanFree | IoFuture | IrqFuture | SchedIoPoll => Arity::Exact(1),
            // Phase-6 deterministic multi-core parallel primitives
            SchedMmap | SchedLoad => Arity::Exact(1),
            SchedFork | SchedWait | SchedWorkers => Arity::Exact(0),
            SchedStore => Arity::Exact(2),
        }
    }
    /// Physical ownership transfer. Other operands are borrowed for the call.
    /// Polymorphic BlackBox is handled from its instantiated operand type.
    pub fn consumes_argument(self,index:usize)->bool {
            (index==0 && matches!(self,Self::TryResizeBuf|Self::ProtectPages|Self::UnmapPages|Self::ScopedWordDrop|Self::DropEmptyMappedPages|Self::FreeBuf|Self::DeviceRelease|Self::DmaSubmit|Self::DmaComplete|Self::DmaFree|Self::IrqRelease|Self::SchedFree|Self::SchedCancel|Self::ChanClose|Self::ChanFree|Self::IrqFuture))
                || (index==1 && matches!(self,Self::SretStore {..}))
    }
    pub fn source_arity(self)->Arity {
        match self {
            // From source the worker function name is an explicit leading
            // argument (`futex_run(worker, word, count)`), even though the
            // SIR variant carries it as a symbol field rather than an operand.
            Self::ScopedRun{..}|Self::ScopedExecute{..}=>Arity::Exact(3),
            Self::Print|Self::Println|Self::Eprintln=>Arity::Variadic,
            Self::BufFill=>Arity::OneOf(2,4),
            Self::BufCopy=>Arity::OneOf(2,5),
            Self::MmioRead=>Arity::Exact(2),
            Self::MmioWrite=>Arity::Exact(3),
            _=>self.sir_arity(),
        }
    }
    /// Only nodes actually lowered in emit_std_call are accepted at runtime.
    /// Other functions may still fold at comptime or lower to dedicated nodes.
    pub fn x86_runtime_supported(self)->bool {
        use StdFn::*;
        match self {
            EmptyBuf | TryResizeBuf | LinuxOsFileGuard | HostCreateNew | HostRenameNew | HostSignal | HostPollOne | HostPollMany | HostSocketOpen | HostSocketOpen6 | HostSocketError | HostSocketDisconnect | HostSocketConnect | HostSocketBind | HostSocketConnect6 | HostSocketMulticast | HostSocketBind6 | HostSocketListen | HostSocketShutdown | HostSocketNonblocking | HostSocketAccept | HostSocketPair | HostXattrGet | HostXattrSet | HostXattrList | HostXattrRemove | HostInotifyOpen | HostInotifyAdd | HostInotifyRemove | HostTimerfdCreate | HostTimerfdSettime | HostTimerfdGettime | HostEpollOpen | HostEpollCtl | HostEpollWait | HostEpollPwait | HostMemfdCreate | HostReadv2 | HostWritev2 | HostPread | HostPwrite | HostFdDup3 | HostFdPipe | HostFdDup | HostFdSync | HostFdDataSync | HostMemfdGetSeals | HostMemfdAddSeal | HostEventfdOpen | HostPidfdOpen | HostPidfdSendSignal | HostSocketOption | HostSocketTimeout | HostSocketMulticastInterface | HostSocketIpOption | HostSocketSend | HostSocketSendTo | HostSocketRecvFrom | HostSocketRecv | HostClockRead | HostSeek | HostTruncate | HostFstat | HostSocketLocal | HostSocketPeer | HostLstat | HostEnvCount | HostEnvAt | HostArgCount | HostArgAt | HostOpen | HostReadByte | HostWriteByte | HostClose | HostRead | HostWrite | HostRun | HostChmod | HostMkdir | HostRemove | HostRename | HostOpenDir | HostReadDir | HostReadlink | HostSymlink | HostLinkat | HostGetcwd | HostUname | HostGetrandom | HostGetcpu | HostSysinfo | HostTimes | HostGetpriority | HostIoprioGet | HostSchedGetscheduler | HostSchedGetparam | HostSchedGetPriorityMin | HostSchedGetPriorityMax | HostSchedRrGetInterval | HostSchedGetattr | HostCapget | HostFallocate | HostFadvise64 | HostSyncFileRange | HostSyncfs | HostFlock | HostSendfile | HostCopyFileRange | HostPreadv | HostPwritev | HostPreadv2 | HostPwritev2 | HostSplice | HostVmsplice | HostTee | HostClockRes | HostClockSleep | HostEpollPwait2 | HostIdentity | HostSessionQuery | HostResIds | HostGroups | HostGroupsCount | HostRlimit | HostRusage | SretBorrow | SretStore {..} | SharedBorrow | SharedRead {..} | Isqrt | Print | Println | Eprintln | PrintInt | PrintHex | PrintBool | StrParseInt | BufWrite | BufRead | SliceFromArray | Wyhash64 | Pow | Gcd | DivOr | ModOr | WrappingAdd | WrappingMul | SaturatingAdd | SaturatingSub | BitGet | BitSet | BitClear | BitToggle | Parity | IsPowerOfTwo | PackU32 | UnpackLo | UnpackHi | ArraySum | DotProduct | AllocBuf | BufLen | FreeBuf | MapPages | ProtectPages | UnmapPages | DropEmptyMappedPages | MappedLen | MappedRead | MappedWrite | AdvisePages | Msync | Mincore | Mlock | Munlock | StrLen | StrEq | StrStartsWith | StrEndsWith | StrContains | StrFind | StrByteAt | Splitmix64 | Crc32c | ConstantTimeEq | XorCipher64 | RandNext | PrintJsonKvInt | ClockNs | Rdtsc | BlackBox | Exit | WriteFile | Fence | Assert | AssertEq | AssertNe | Fsqrt | RsqrtFast | FloatToBits | BitsToFloat | IntToFloat | FloatToInt | SwissMatchMask | EytzingerSearch | SliceFromBuf | SliceLen | SliceGet { .. } | SliceSet { .. } | SliceSum { .. } | Fabs | Ffloor | Fceil | Ftrunc | Fround | Fmin | Fmax | Copysign | SpinLoopHint | AtomicLoad | AtomicStore | AtomicFetchAdd | AtomicCas | GetPid | FileExists | FileSize | BufCopy | BufFill | BytesAsStr | StrSlice | StrTrim | StrEqIgnoreCase | StrHash64 | FatPtrRawPtr | FatPtrRawLen | FatPtrMake | SliceSubslice { .. } | MulHi64 | UMulHi64 | DeviceClaim | DeviceRelease | MmioRead | MmioWrite | DmaAlloc | DmaRead | DmaWrite | DmaSubmit | DmaComplete | DmaFree | IrqClaim | IrqRelease | IrqEnable | IrqDisable | IrqAck | IrqPending | HostXattrPathGet | HostXattrPathSet | HostXattrPathList | HostXattrPathRemove | HostXattrLpathGet | HostXattrLpathSet | HostXattrLpathList | HostXattrLpathRemove | HostSocketSendMsg | HostSocketRecvMsg | HostSocketSendMmsg | HostSocketRecvMmsg | HostNanosleep | HostMembarrier | Mlock2 | HostStatx | HostFstatat | HostAccess | HostFaccessat | HostFaccessat2 | HostStatfs | HostFstatfs | HostFchmod | HostFchmodat | HostFchown | HostFchownat | HostLchown | HostMkdirat | HostTruncatePath | HostSetpgid | HostSetsid | HostSetpriority | HostSetrlimit | HostReadahead | HostOpenat2 | HostPidfdGetfd | HostUtime | HostUtimes | HostFutimesat | HostUtimensat | HostRunAt | FutexWaitv | FutexWake | HostSigProcmask | HostSigpending | HostSigsuspend | HostSigtimedwait | HostSigqueue | HostTgSigqueue | HostSignalfd | HostTgkill | HostPselect | HostWaitid | HostSchedYield | HostSchedSetparam | HostSchedSetscheduler | HostSchedSetaffinity | HostSchedSetattr => true,
            ScopedExecute {..} | ScopedRun {..} | ScopedWordCreate | ScopedWordDrop | ScopedWordLoad | ScopedWordStore | ScopedWordCas | ScopedWordWait | ScopedWordWake => true,            SchedSpawn | SchedPoll | SchedValue | SchedYield | SchedSelect2 | SchedSelect3 | SchedRun | SchedFree | SchedCancel => true,
            ChanCreate | ChanSend | ChanReceive | ChanClose | ChanFree => true,
            IoFuture | IrqFuture | SchedIoPoll => true,
            SchedMmap | SchedFork | SchedWait | SchedLoad | SchedStore | SchedWorkers => true,
            Utf8IsValid | Abs | Min | Max | Clamp | Lcm | DivCeil | ModPow | Fib | Factorial | Binom | IsPrime | SinFixed | CosFixed | Lerp | Popcnt | Clz | Ctz | Bswap | Rotl | Rotr | ReverseBits | NextPow2 | Len | GetOr | ArrayMin | ArrayMax | ArrayContains | ArrayCount | ArraySort | BinarySearch | ArrayReverse | StrCountByte | StrIsAscii | Fnv1a64 | SiphashRound | Crc32Int | ChaChaQuarter | RandRange | HexNibble | Base64EncodedLen | PrintJsonKvStr | Fma | StrParseFloat => false,
        }
    }
}

#[cfg(test)]
pub(crate) const ALL: &[StdFn] = &[
    StdFn::EmptyBuf,
    StdFn::TryResizeBuf,
    StdFn::HostCreateNew,
    StdFn::HostRenameNew,
    StdFn::HostClockRead,
    StdFn::HostEnvCount,
    StdFn::HostEnvAt,
    StdFn::HostArgCount,
    StdFn::HostArgAt,
    StdFn::HostOpen,
    StdFn::LinuxOsFileGuard,
    StdFn::HostReadByte,
    StdFn::HostWriteByte,
    StdFn::HostClose,
    StdFn::HostRun,
    StdFn::HostSignal,
    StdFn::HostPollOne,
    StdFn::HostPollMany,
    StdFn::HostSocketOpen,
    StdFn::HostSocketOpen6,
    StdFn::HostSocketError,
    StdFn::HostSocketDisconnect,
    StdFn::HostSocketConnect,
    StdFn::HostSocketBind,
    StdFn::HostSocketConnect6,
    StdFn::HostSocketMulticast,
    StdFn::HostSocketBind6,
    StdFn::HostSocketListen,
    StdFn::HostSocketShutdown,
    StdFn::HostSocketNonblocking,
    StdFn::HostSocketAccept,
    StdFn::HostSocketPair,
    StdFn::HostXattrGet,
    StdFn::HostXattrSet,
    StdFn::HostXattrList,
    StdFn::HostXattrRemove,
    StdFn::HostXattrPathGet,
    StdFn::HostXattrPathSet,
    StdFn::HostXattrPathList,
    StdFn::HostXattrPathRemove,
    StdFn::HostXattrLpathGet,
    StdFn::HostXattrLpathSet,
    StdFn::HostXattrLpathList,
    StdFn::HostXattrLpathRemove,
    StdFn::HostInotifyOpen,
    StdFn::HostInotifyAdd,
    StdFn::HostInotifyRemove,
    StdFn::HostTimerfdCreate,
    StdFn::HostTimerfdSettime,
    StdFn::HostTimerfdGettime,
    StdFn::HostEpollOpen,
    StdFn::HostEpollCtl,
    StdFn::HostEpollWait,
    StdFn::HostEpollPwait,
    StdFn::HostMemfdCreate,
    StdFn::HostReadv2,
    StdFn::HostWritev2,
    StdFn::HostPread,
    StdFn::HostPwrite,
    StdFn::HostFdDup3,
    StdFn::HostFdPipe,
    StdFn::HostFdDup,
    StdFn::HostFdSync,
    StdFn::HostFdDataSync,
    StdFn::HostMemfdGetSeals,
    StdFn::HostMemfdAddSeal,
    StdFn::HostEventfdOpen,
    StdFn::HostPidfdOpen,
    StdFn::HostPidfdSendSignal,
    StdFn::HostSocketOption,
    StdFn::HostSocketTimeout,
    StdFn::HostSocketMulticastInterface,
    StdFn::HostSocketIpOption,
    StdFn::HostSocketSend,
    StdFn::HostSocketSendTo,
    StdFn::HostSocketRecvFrom,
    StdFn::HostSocketRecv,
    StdFn::HostSocketSendMsg,
    StdFn::HostSocketRecvMsg,
    StdFn::HostSocketSendMmsg,
    StdFn::HostSocketRecvMmsg,
    StdFn::HostChmod,
    StdFn::HostMkdir,
    StdFn::HostRemove,
    StdFn::HostRename,
    StdFn::HostOpenDir,
    StdFn::HostReadDir,
    StdFn::HostLstat,
    StdFn::HostReadlink,
    StdFn::HostSymlink,
    StdFn::HostLinkat,
    StdFn::HostGetcwd,
    StdFn::HostUname,
    StdFn::HostGetrandom,
    StdFn::HostGetcpu,
    StdFn::HostSysinfo,
    StdFn::HostTimes,
    StdFn::HostGetpriority,
    StdFn::HostIoprioGet,
    StdFn::HostSchedGetscheduler,
    StdFn::HostSchedGetparam,
    StdFn::HostSchedGetPriorityMin,
    StdFn::HostSchedGetPriorityMax,
    StdFn::HostSchedRrGetInterval,
    StdFn::HostSchedGetattr,
    StdFn::HostSigProcmask,
    StdFn::HostSigpending,
    StdFn::HostSigsuspend,
    StdFn::HostSigtimedwait,
    StdFn::HostSigqueue,
    StdFn::HostTgSigqueue,
    StdFn::HostSignalfd,
    StdFn::HostTgkill,
    StdFn::HostPselect,
    StdFn::HostWaitid,
    StdFn::HostSchedYield,
    StdFn::HostSchedSetparam,
    StdFn::HostSchedSetscheduler,
    StdFn::HostSchedSetaffinity,
    StdFn::HostSchedSetattr,
    StdFn::HostCapget,
    StdFn::HostFallocate,
    StdFn::HostFadvise64,
    StdFn::HostSyncFileRange,
    StdFn::HostSyncfs,
    StdFn::HostFlock,
    StdFn::HostSendfile,
    StdFn::HostCopyFileRange,
    StdFn::HostPreadv,
    StdFn::HostPwritev,
    StdFn::HostPreadv2,
    StdFn::HostPwritev2,
    StdFn::HostSplice,
    StdFn::HostVmsplice,
    StdFn::HostTee,
    StdFn::HostSetpgid,
    StdFn::HostSetsid,
    StdFn::HostSetpriority,
    StdFn::HostSetrlimit,
    StdFn::HostReadahead,
    StdFn::HostOpenat2,
    StdFn::HostPidfdGetfd,
    StdFn::HostUtime,
    StdFn::HostUtimes,
    StdFn::HostFutimesat,
    StdFn::HostUtimensat,
    StdFn::HostRunAt,
    StdFn::FutexWaitv,
    StdFn::FutexWake,
    StdFn::HostClockRes,
    StdFn::HostClockSleep,
    StdFn::HostNanosleep,
    StdFn::HostMembarrier,
    StdFn::HostEpollPwait2,
    StdFn::HostIdentity,
    StdFn::HostSessionQuery,
    StdFn::HostResIds,
    StdFn::HostGroups,
    StdFn::HostGroupsCount,
    StdFn::HostRlimit,
    StdFn::HostRusage,
    StdFn::HostStatx,
    StdFn::HostFstatat,
    StdFn::HostAccess,
    StdFn::HostFaccessat,
    StdFn::HostFaccessat2,
    StdFn::HostStatfs,
    StdFn::HostFstatfs,
    StdFn::HostFchmod,
    StdFn::HostFchmodat,
    StdFn::HostFchown,
    StdFn::HostFchownat,
    StdFn::HostLchown,
    StdFn::HostMkdirat,
    StdFn::HostTruncatePath,
    StdFn::HostSeek,
    StdFn::HostTruncate,
    StdFn::HostFstat,
    StdFn::HostSocketLocal,
    StdFn::HostSocketPeer,
    StdFn::HostRead,
    StdFn::HostWrite,
    StdFn::SretBorrow,
    StdFn::SretStore {field:0},
    StdFn::SharedBorrow,
    StdFn::SharedRead {kind:crate::stdlib::RefKind::Int},
    StdFn::SharedRead {kind:crate::stdlib::RefKind::Bool},
    StdFn::SharedRead {kind:crate::stdlib::RefKind::Float},
    StdFn::Print,
    StdFn::Println,
    StdFn::Eprintln,
    StdFn::PrintInt,
    StdFn::PrintHex,
    StdFn::PrintBool,
    StdFn::Abs,
    StdFn::Min,
    StdFn::Max,
    StdFn::Clamp,
    StdFn::Pow,
    StdFn::Isqrt,
    StdFn::Gcd,
    StdFn::Lcm,
    StdFn::DivOr,
    StdFn::ModOr,
    StdFn::DivCeil,
    StdFn::ModPow,
    StdFn::Fib,
    StdFn::Factorial,
    StdFn::Binom,
    StdFn::IsPrime,
    StdFn::SinFixed,
    StdFn::CosFixed,
    StdFn::Lerp,
    StdFn::WrappingAdd,
    StdFn::WrappingMul,
    StdFn::SaturatingAdd,
    StdFn::SaturatingSub,
    StdFn::Popcnt,
    StdFn::Clz,
    StdFn::Ctz,
    StdFn::Bswap,
    StdFn::Rotl,
    StdFn::Rotr,
    StdFn::BitGet,
    StdFn::BitSet,
    StdFn::BitClear,
    StdFn::BitToggle,
    StdFn::ReverseBits,
    StdFn::Parity,
    StdFn::IsPowerOfTwo,
    StdFn::NextPow2,
    StdFn::PackU32,
    StdFn::UnpackLo,
    StdFn::UnpackHi,
    StdFn::Len,
    StdFn::GetOr,
    StdFn::ArraySum,
    StdFn::ArrayMin,
    StdFn::ArrayMax,
    StdFn::DotProduct,
    StdFn::ArrayContains,
    StdFn::ArrayCount,
    StdFn::ArraySort,
    StdFn::BinarySearch,
    StdFn::ArrayReverse,
    StdFn::AllocBuf,
    StdFn::BufWrite,
    StdFn::BufRead,
    StdFn::BufLen,
    StdFn::FreeBuf,
    StdFn::MapPages,
    StdFn::ProtectPages,
    StdFn::UnmapPages,
    StdFn::DropEmptyMappedPages,
    StdFn::MappedLen,
    StdFn::MappedRead,
    StdFn::MappedWrite,
    StdFn::AdvisePages,
    StdFn::Msync,
    StdFn::Mincore,
    StdFn::Mlock,
    StdFn::Mlock2,
    StdFn::Munlock,
    StdFn::ScopedExecute {worker:0}, StdFn::ScopedRun {worker:0}, StdFn::ScopedWordCreate, StdFn::ScopedWordDrop, StdFn::ScopedWordLoad, StdFn::ScopedWordStore, StdFn::ScopedWordCas, StdFn::ScopedWordWait, StdFn::ScopedWordWake,
    StdFn::StrLen,
    StdFn::StrEq,
    StdFn::StrStartsWith,
    StdFn::StrEndsWith,
    StdFn::StrContains,
    StdFn::StrFind,
    StdFn::StrByteAt,
    StdFn::StrParseInt,
    StdFn::StrCountByte,
    StdFn::StrIsAscii,
    StdFn::Fnv1a64,
    StdFn::Wyhash64,
    StdFn::Splitmix64,
    StdFn::SiphashRound,
    StdFn::Crc32Int,
    StdFn::Crc32c,
    StdFn::ChaChaQuarter,
    StdFn::ConstantTimeEq,
    StdFn::XorCipher64,
    StdFn::RandNext,
    StdFn::RandRange,
    StdFn::HexNibble,
    StdFn::Base64EncodedLen,
    StdFn::PrintJsonKvInt,
    StdFn::PrintJsonKvStr,
    StdFn::ClockNs,
    StdFn::Rdtsc,
    StdFn::BlackBox,
    StdFn::Exit,
    StdFn::WriteFile,
    StdFn::Fence,
    StdFn::Assert,
    StdFn::AssertEq,
    StdFn::AssertNe,
    StdFn::Fma,
    StdFn::Fsqrt,
    StdFn::RsqrtFast,
    StdFn::FloatToBits,
    StdFn::BitsToFloat,
    StdFn::IntToFloat,
    StdFn::FloatToInt,
    StdFn::SwissMatchMask,
    StdFn::EytzingerSearch,
    StdFn::Utf8IsValid,
    StdFn::StrParseFloat,
    StdFn::SliceFromArray,
    StdFn::SliceFromBuf,
    StdFn::SliceLen,
    StdFn::SliceGet { elem_size:8,signed:true,bits:64,is_f32:false },
    StdFn::SliceSet { elem_size:8,is_f32:false },
    StdFn::SliceSum { elem_size:8,signed:true,bits:64 },
    StdFn::Fabs,
    StdFn::Ffloor,
    StdFn::Fceil,
    StdFn::Ftrunc,
    StdFn::Fround,
    StdFn::Fmin,
    StdFn::Fmax,
    StdFn::Copysign,
    StdFn::SpinLoopHint,
    StdFn::AtomicLoad,
    StdFn::AtomicStore,
    StdFn::AtomicFetchAdd,
    StdFn::AtomicCas,
    StdFn::GetPid,
    StdFn::FileExists,
    StdFn::FileSize,
    StdFn::BufCopy,
    StdFn::BufFill,
    StdFn::BytesAsStr,
    StdFn::StrSlice,
    StdFn::StrTrim,
    StdFn::StrEqIgnoreCase,
    StdFn::StrHash64,
    StdFn::FatPtrRawPtr,
    StdFn::FatPtrRawLen,
    StdFn::FatPtrMake,
    StdFn::SliceSubslice { elem_size:8 },
    StdFn::MulHi64,
    StdFn::UMulHi64,
    StdFn::DeviceClaim,
    StdFn::DeviceRelease,
    StdFn::MmioRead,
    StdFn::MmioWrite,
    StdFn::DmaAlloc,
    StdFn::DmaRead,
    StdFn::DmaWrite,
    StdFn::DmaSubmit,
    StdFn::DmaComplete,
    StdFn::DmaFree,
    StdFn::SchedSpawn,
    StdFn::SchedPoll,
    StdFn::SchedValue,
    StdFn::SchedYield,
    StdFn::SchedSelect2,
    StdFn::SchedSelect3,
    StdFn::SchedRun,
    StdFn::SchedFree,
    StdFn::SchedCancel,
    StdFn::ChanCreate,
    StdFn::ChanSend,
    StdFn::ChanReceive,
    StdFn::ChanClose,
    StdFn::ChanFree,
    StdFn::IoFuture,
    StdFn::IrqFuture,
    StdFn::SchedIoPoll,
    StdFn::SchedMmap,
    StdFn::SchedFork,
    StdFn::SchedWait,
    StdFn::SchedLoad,
    StdFn::SchedStore,
    StdFn::SchedWorkers,
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_intrinsics_reject_invalid_sir_arity_before_codegen() {
        use crate::ast::*;
        let base=crate::compile_to_sir_with_tier("fn main() -> int { return 0 }",OptTier::O0).unwrap();
        for &func in ALL {
            for n in 0..8 {
                if func.sir_arity().accepts(n) { continue; }
                let mut p=base.clone();
                p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall { func,args:vec![SirExpr::Int(0);n] }));
                let err=crate::sir_verify::verify_program(&p).unwrap_err();
                assert_eq!(err.code,"E0901","{func:?}/{n}");
                assert!(err.title.contains("intrinsic arity"),"{func:?}/{n}: {}",err.title);
                assert!(crate::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).is_err());
            }
        }
    }
    #[test]
    fn every_unimplemented_runtime_variant_fails_the_x86_gate() {
        use crate::ast::*;
        let base=crate::compile_to_sir_with_tier("fn main() -> int { return 0 }",OptTier::O0).unwrap();
        for &func in ALL {
            if func.x86_runtime_supported() { continue; }
            let n=(0..8).find(|&n|func.sir_arity().accepts(n)).unwrap();
            let mut p=base.clone();
            p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall { func,args:vec![SirExpr::Int(0);n] }));
            // Deliberately bogus scalar placeholders may now fail the type
            // gate before capability checking. Target validation itself still
            // has to reject every unsupported intrinsic with E0902.
            let structural=crate::sir_verify::verify_program(&p);
            if let Err(e)=&structural {assert_eq!(e.code,"E0901");}
            for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64] {
                assert_eq!(crate::sir_verify::verify_target(&p,target).unwrap_err().code,"E0902","{func:?}");
                assert_eq!(crate::codegen_x86_64::CodegenX86_64::emit_binary(&p,target).unwrap_err().code,if structural.is_ok(){"E0902"}else{"E0901"},"{func:?}");
            }
        }
    }
    #[test]
    fn every_intrinsic_has_a_complete_operand_and_result_schema() {
        assert_eq!(ALL.len(),385);
        for &func in ALL {
            if matches!(func,StdFn::Print|StdFn::Println|StdFn::Eprintln){continue;}
            let signature=func.signature();
            assert!(func.sir_arity().accepts(signature.arguments.len()),"{func:?}");
            if let ResultKind::Argument(i)=signature.result {assert!(i<signature.arguments.len(),"{func:?}");}
        }
    }
    #[test]
    fn scoped_futex_intrinsics_are_internal_typed_effectful_and_fail_closed() {
        use crate::ast::*;
        let base=crate::compile_to_sir_with_tier("fn main()->int{return 0}",OptTier::O0).unwrap();
        for func in [StdFn::ScopedWordLoad,StdFn::ScopedWordStore,StdFn::ScopedWordCas,StdFn::ScopedWordWait,StdFn::ScopedWordWake] {
            let sig=func.signature();
            assert_eq!(sig.arguments[0],ArgKind::ScopedWordAccess);
            assert!(ArgKind::ScopedWordAccess.accepts_type(&Type::ScopedFutexWord));
            assert!(ArgKind::ScopedWordAccess.accepts_type(&Type::ScopedFutexParticipant));
            assert!(!ArgKind::ScopedWord.accepts_type(&Type::ScopedFutexParticipant));
            assert!(ArgKind::ScopedWord.accepts_type(&Type::ScopedFutexWord));
            assert!(!ArgKind::ScopedWord.accepts_type(&Type::int()));
            assert!(!func.is_pure());
            assert!(func.x86_runtime_supported() && func.linux_only_host());
            let mut p=base.clone();
            p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {func,args:vec![SirExpr::Int(0);sig.arguments.len()]}));
            assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901","forged {func:?}");
            for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
                assert_eq!(crate::sir_verify::verify_target(&p,target).unwrap_err().code,"E0902","{func:?} {target:?}");
            }
            let mut p=base.clone();
            p.funcs[0].locals.push(LocalSlot {name:"owner".into(),ty:Type::ScopedFutexWord,qword_count:1});
            // The bounded owner form admits a direct, inert owner local
            // (no operation bound to it): it can never hold a word because
            // no create site exists, and the independent optimizer fence
            // still forces identity for any program carrying the reserved
            // type. Every forged operation above stays E0901.
            crate::sir_verify::verify_program(&p).unwrap_or_else(|e|panic!("inert owner local must stay admissible for {func:?}: {e:?}"));
            assert!(crate::sir_scope_confinement::reject_optimizer_operations(
                &p,crate::sir_verify::VerificationLimits::default().max_nodes).is_err(),
                "optimizer fence must stay closed for {func:?}");
        }
        for func in [StdFn::ScopedExecute {worker:0},StdFn::ScopedExecute {worker:usize::MAX}] {
            assert_eq!(func.signature().arguments,&[ArgKind::Int,ArgKind::Int]);
            assert_eq!(func.signature().result,ResultKind::Int);
            assert!(!func.is_pure() && func.x86_runtime_supported() && func.linux_only_host());
            let mut p=base.clone();
            p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {func,args:vec![SirExpr::Int(0);2]}));
            assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
            for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
                assert_eq!(crate::sir_verify::verify_target(&p,target).unwrap_err().code,"E0902","{func:?} {target:?}");
            }
        }
        for func in [StdFn::ScopedRun {worker:0},StdFn::ScopedRun {worker:usize::MAX}] {
            assert_eq!(func.signature().arguments,&[ArgKind::ScopedWord,ArgKind::Int]);
            assert_eq!(func.signature().result,ResultKind::Int);
            assert!(!func.is_pure() && func.x86_runtime_supported() && func.linux_only_host());
            let mut p=base.clone();
            p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {func,args:vec![SirExpr::Int(0);2]}));
            assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
            for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
                assert_eq!(crate::sir_verify::verify_target(&p,target).unwrap_err().code,"E0902","{func:?} {target:?}");
            }
        }
        for func in [StdFn::ScopedWordCreate,StdFn::ScopedWordDrop] {
            assert_eq!(func.signature().result,ResultKind::ScopedWord);
            assert_eq!(func.signature().arguments[1],ArgKind::Slice);
            assert!(!func.is_pure() && func.linux_only_host());
            assert_eq!(func.consumes_argument(0),func==StdFn::ScopedWordDrop);
            let mut p=base.clone();
            p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {func,args:vec![SirExpr::Int(0);2]}));
            assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
            for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
                assert_eq!(crate::sir_verify::verify_target(&p,target).unwrap_err().code,"E0902","{func:?} {target:?}");
            }
        }
        for ty in ["ScopedFutexWord","ScopedFutexParticipant"] {
            let src=format!("fn f(x:{ty})->int {{return 0}}\nfn main()->int {{return 0}}");
            assert!(crate::compile_to_sir_with_tier(&src,OptTier::O0).is_err(),"{ty} must not be source-resolvable");
        }
        for name in ["scoped_execute","scoped_run","scoped_word_create","scoped_word_drop","scoped_word_load","scoped_word_store","scoped_word_cas","scoped_word_wait","scoped_word_wake"] {
            assert!(StdFn::resolve(None,name).is_none());
            assert!(StdFn::resolve(Some("os"),name).is_none());
        }
    }
    #[test]
    fn source_overloads_and_lowered_forms_are_distinct() {
        assert!(StdFn::BufFill.source_arity().accepts(2));
        assert!(!StdFn::BufFill.sir_arity().accepts(2));
        assert!(StdFn::Print.source_arity().accepts(3));
        assert!(!StdFn::Print.sir_arity().accepts(3));
        assert!(StdFn::MmioRead.source_arity().accepts(2));
        assert!(!StdFn::MmioRead.sir_arity().accepts(2));
    }
}

/// Lowered physical operand/result contracts, not a complete borrow/effects model.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum ArgKind { Sret, Ref, Int,Bool,Float,Str,Array,Owned,Mapped,ScopedWord,ScopedWordAccess,PageAccess,PageAdvice,Slice,ByteSlice {mutable:bool},Device,Irq,Dma,Flight,Any,ArrayOrSlice,Word,FatPtr,Hashable,Sized,NominalStruct,Scalar }
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum ResultKind { Sret, Ref, Int,Bool,Float,Str,Void,Owned,Mapped,ScopedWord,Slice,Device,Irq,Dma,Flight,Fat,Argument(usize),Future,Chan }
pub struct Signature { pub arguments:&'static [ArgKind], pub result:ResultKind }
impl StdFn {
    pub fn signature(self)->Signature {
        use StdFn::*;
        match self {
            EmptyBuf=>Signature {arguments:&[],result:ResultKind::Owned},
            TryResizeBuf=>Signature {arguments:&[ArgKind::Owned,ArgKind::Int,ArgKind::Slice],result:ResultKind::Owned},
            HostSigProcmask=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostPselect=>Signature {arguments:&[ArgKind::ByteSlice {mutable:true},ArgKind::Int],result:ResultKind::Int},
            HostWaitid=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostLstat=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostSeek|HostSigtimedwait|HostSigqueue|HostTgkill|HostSchedSetscheduler=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostTruncate|HostSessionQuery|HostFchmod|HostSetpgid|HostPidfdGetfd|HostSignalfd|HostSchedSetparam|HostSchedSetaffinity=>Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSetpriority|HostSetrlimit|HostReadahead=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostUtime=>Signature {arguments:&[ArgKind::Str,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostUtimes=>Signature {arguments:&[ArgKind::Str,ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostOpenat2=>Signature {arguments:&[ArgKind::Int,ArgKind::Str,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostFutimesat=>Signature {arguments:&[ArgKind::Int,ArgKind::Str,ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostUtimensat=>Signature {arguments:&[ArgKind::Int,ArgKind::Str,ArgKind::ByteSlice {mutable:false},ArgKind::Int],result:ResultKind::Int},
            HostRunAt=>Signature {arguments:&[ArgKind::Int,ArgKind::Str,ArgKind::ByteSlice {mutable:false},ArgKind::Int],result:ResultKind::Int},
            HostClockRead|HostFstat|HostSocketLocal|HostSocketPeer|HostReadDir|HostTimerfdGettime|HostGetrandom|HostSchedGetparam|HostSchedRrGetInterval|HostSchedGetattr|HostCapget|HostClockRes|HostResIds|HostGroups|HostRlimit|HostRusage|HostFstatfs|HostSchedSetattr=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostFallocate|HostFadvise64|HostSyncFileRange|HostSendfile|HostTgSigqueue=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostPreadv=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::ByteSlice {mutable:true},ArgKind::Int],result:ResultKind::Int},
            HostPwritev=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::ByteSlice {mutable:false},ArgKind::Int],result:ResultKind::Int},
            HostPreadv2=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostPwritev2=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::ByteSlice {mutable:false},ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSplice=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostTee=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostVmsplice=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::Int],result:ResultKind::Int},
            HostFlock|HostClockSleep=>Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSyncfs=>Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            HostMembarrier|HostNanosleep=>Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            HostCopyFileRange=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostEpollPwait2=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::ByteSlice {mutable:false}],result:ResultKind::Int},
            HostXattrGet|HostFstatat=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:true},ArgKind::Int],result:ResultKind::Int},
            HostXattrPathGet|HostXattrLpathGet=>Signature {arguments:&[ArgKind::Str,ArgKind::Str,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostStatfs=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostStatx=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostFaccessat|HostFaccessat2|HostFchmodat=>Signature {arguments:&[ArgKind::Str,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostAccess|HostTruncatePath=>Signature {arguments:&[ArgKind::Str,ArgKind::Int],result:ResultKind::Int},
            HostFchown=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostLchown|HostMkdirat=>Signature {arguments:&[ArgKind::Str,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostFchownat=>Signature {arguments:&[ArgKind::Str,ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostReadlink=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:true},ArgKind::Int],result:ResultKind::Int},
            HostGetcwd|HostUname|HostGetcpu|HostSysinfo|HostTimes|HostSigpending=>Signature {arguments:&[ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostGetpriority|HostIoprioGet=>Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSchedGetscheduler|HostSchedGetPriorityMin|HostSchedGetPriorityMax|HostSigsuspend=>Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            HostSymlink=>Signature {arguments:&[ArgKind::Str,ArgKind::Str,ArgKind::Int],result:ResultKind::Int},
            HostLinkat=>Signature {arguments:&[ArgKind::Str,ArgKind::Str,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostXattrSet=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:false},ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostXattrPathSet|HostXattrLpathSet=>Signature {arguments:&[ArgKind::Str,ArgKind::Str,ArgKind::ByteSlice {mutable:false},ArgKind::Int],result:ResultKind::Int},
            HostXattrList=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostXattrPathList|HostXattrLpathList=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostXattrRemove=>Signature {arguments:&[ArgKind::Str,ArgKind::Int],result:ResultKind::Int},
            HostXattrPathRemove|HostXattrLpathRemove=>Signature {arguments:&[ArgKind::Str,ArgKind::Str],result:ResultKind::Int},
            HostInotifyAdd=>Signature {arguments:&[ArgKind::Str,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostMemfdCreate|HostCreateNew|HostOpenDir=>Signature {arguments:&[ArgKind::Str],result:ResultKind::Int},
            HostRenameNew|HostRename=>Signature {arguments:&[ArgKind::Str,ArgKind::Str],result:ResultKind::Int},
            HostRun=>Signature {arguments:&[ArgKind::Str,ArgKind::ByteSlice {mutable:false},ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostReadv2|HostWritev2=>Signature {arguments:if self==HostReadv2 {&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::ByteSlice {mutable:true}]}else{&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::ByteSlice {mutable:false}]},result:ResultKind::Int},
            HostPread|HostPwrite=>Signature {arguments:if self==HostPread {&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::Int,ArgKind::Int]}else{&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::Int,ArgKind::Int,ArgKind::Int]},result:ResultKind::Int},
            HostRead|HostWrite=>Signature {arguments:if self==HostRead {&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::Int]}else{&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::Int,ArgKind::Int]},result:ResultKind::Int},
            HostEnvCount|HostArgCount|HostGroupsCount|HostSetsid|HostSchedYield=>Signature {arguments:&[],result:ResultKind::Int},
            HostEnvAt|HostArgAt=>Signature {arguments:&[ArgKind::Int],result:ResultKind::Str},
            HostOpen|HostChmod|HostMkdir|HostRemove=>Signature {arguments:&[ArgKind::Str,ArgKind::Int],result:ResultKind::Int},
            HostReadByte|HostClose=>Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            LinuxOsFileGuard=>Signature {arguments:&[],result:ResultKind::Void},
            HostWriteByte|HostSignal=>Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostInotifyOpen|HostEpollOpen|HostFdPipe|HostFdDup|HostFdSync|HostFdDataSync|HostMemfdGetSeals|HostSocketOpen|HostSocketOpen6|HostSocketError|HostSocketDisconnect|HostSocketAccept|HostPidfdOpen=>Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            HostSocketPair=>Signature {arguments:&[],result:ResultKind::Int},
            HostFdDup3|HostInotifyRemove|HostMemfdAddSeal|HostSocketListen|HostSocketShutdown|HostSocketNonblocking|HostEventfdOpen|HostPidfdSendSignal|HostTimerfdCreate=>Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSocketConnect|HostSocketBind|HostSocketOption|HostSocketTimeout|HostSocketMulticastInterface=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSocketConnect6|HostSocketMulticast|HostSocketBind6=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSocketIpOption|HostEpollCtl|HostTimerfdSettime=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostSocketRecvFrom=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::Int,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostSocketSendTo=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::Int,ArgKind::Int,ArgKind::ByteSlice {mutable:false}],result:ResultKind::Int},
            HostSocketSend|HostSocketRecv=>Signature {arguments:if self==HostSocketRecv {&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::Int]}else{&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::Int,ArgKind::Int]},result:ResultKind::Int},
            HostSocketSendMsg=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::ByteSlice {mutable:false},ArgKind::Int],result:ResultKind::Int},
            HostSocketRecvMsg=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::ByteSlice {mutable:true},ArgKind::Int],result:ResultKind::Int},
            HostSocketSendMmsg=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:false},ArgKind::ByteSlice {mutable:false},ArgKind::Int],result:ResultKind::Int},
            HostSocketRecvMmsg=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::ByteSlice {mutable:true},ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            HostPollOne=>Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostPollMany=>Signature {arguments:&[ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            HostEpollWait=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::Int],result:ResultKind::Int},
            HostEpollPwait=>Signature {arguments:&[ArgKind::Int,ArgKind::ByteSlice {mutable:true},ArgKind::Int,ArgKind::ByteSlice {mutable:false}],result:ResultKind::Int},
            SretBorrow=>Signature {arguments:&[ArgKind::NominalStruct],result:ResultKind::Sret},
            SretStore {..}=>Signature {arguments:&[ArgKind::Sret,ArgKind::Any],result:ResultKind::Void},
            SharedBorrow=>Signature {arguments:&[ArgKind::Scalar],result:ResultKind::Ref},
            SharedRead {kind}=>Signature {arguments:&[ArgKind::Ref],result:match kind {crate::stdlib::RefKind::Int=>ResultKind::Int,crate::stdlib::RefKind::Bool=>ResultKind::Bool,crate::stdlib::RefKind::Float=>ResultKind::Float}},
            SliceGet {is_f32:true,..}=>Signature {arguments:&[ArgKind::Slice,ArgKind::Int],result:ResultKind::Float},
            Print | Println | Eprintln | Fence | SpinLoopHint => Signature {arguments:&[],result:ResultKind::Void},
            PrintInt | PrintHex | Exit => Signature {arguments:&[ArgKind::Int],result:ResultKind::Void},
            PrintBool | Assert => Signature {arguments:&[ArgKind::Bool],result:ResultKind::Void},
            Abs | Isqrt | Fib | Factorial | SinFixed | CosFixed | Popcnt | Clz | Ctz | Bswap | ReverseBits | Parity | NextPow2 | UnpackLo | UnpackHi | Splitmix64 | Crc32Int | RandNext | HexNibble | Base64EncodedLen | HostIdentity => Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            Min | Max | Pow | Gcd | Lcm | DivCeil | Binom | WrappingAdd | WrappingMul | SaturatingAdd | SaturatingSub | Rotl | Rotr | BitGet | BitSet | BitClear | BitToggle | PackU32 | Wyhash64 | SiphashRound | XorCipher64 | SwissMatchMask | MulHi64 | UMulHi64 => Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            Clamp | DivOr | ModOr | ModPow | Lerp | ChaChaQuarter | RandRange => Signature {arguments:&[ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            IsPrime | IsPowerOfTwo => Signature {arguments:&[ArgKind::Int],result:ResultKind::Bool},
            Len => Signature {arguments:&[ArgKind::Sized],result:ResultKind::Int},
            GetOr => Signature {arguments:&[ArgKind::Array,ArgKind::Int,ArgKind::Any],result:ResultKind::Argument(2)},
            ArraySum | ArrayMin | ArrayMax => Signature {arguments:&[ArgKind::ArrayOrSlice],result:ResultKind::Int},
            DotProduct => Signature {arguments:&[ArgKind::Array,ArgKind::Array],result:ResultKind::Int},
            ArrayContains => Signature {arguments:&[ArgKind::Array,ArgKind::Any],result:ResultKind::Bool},
            ArrayCount | BinarySearch => Signature {arguments:&[ArgKind::Array,ArgKind::Any],result:ResultKind::Int},
            ArraySort | ArrayReverse => Signature {arguments:&[ArgKind::Array],result:ResultKind::Void},
            AllocBuf => Signature {arguments:&[ArgKind::Int],result:ResultKind::Owned},
            MapPages => Signature {arguments:&[ArgKind::Int,ArgKind::Slice],result:ResultKind::Mapped},
            ProtectPages => Signature {arguments:&[ArgKind::Mapped,ArgKind::PageAccess,ArgKind::Slice],result:ResultKind::Mapped},
            UnmapPages => Signature {arguments:&[ArgKind::Mapped,ArgKind::Slice],result:ResultKind::Mapped},
            DropEmptyMappedPages => Signature {arguments:&[ArgKind::Mapped],result:ResultKind::Void},
            MappedLen => Signature {arguments:&[ArgKind::Mapped],result:ResultKind::Int},
            MappedRead => Signature {arguments:&[ArgKind::Mapped,ArgKind::Int],result:ResultKind::Int},
            MappedWrite => Signature {arguments:&[ArgKind::Mapped,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            AdvisePages => Signature {arguments:&[ArgKind::Mapped,ArgKind::PageAdvice],result:ResultKind::Int},
            Msync|FutexWaitv => Signature {arguments:&[ArgKind::Mapped,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            Mincore => Signature {arguments:&[ArgKind::Mapped,ArgKind::Int,ArgKind::Int,ArgKind::ByteSlice {mutable:true}],result:ResultKind::Int},
            Mlock|Munlock|FutexWake => Signature {arguments:&[ArgKind::Mapped,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            Mlock2 => Signature {arguments:&[ArgKind::Mapped,ArgKind::Int,ArgKind::Int,ArgKind::Bool],result:ResultKind::Int},
            ScopedExecute {..} => Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            ScopedRun {..} => Signature {arguments:&[ArgKind::ScopedWord,ArgKind::Int],result:ResultKind::Int},
            ScopedWordCreate => Signature {arguments:&[ArgKind::Int,ArgKind::Slice],result:ResultKind::ScopedWord},
            ScopedWordDrop => Signature {arguments:&[ArgKind::ScopedWord,ArgKind::Slice],result:ResultKind::ScopedWord},
            ScopedWordLoad => Signature {arguments:&[ArgKind::ScopedWordAccess],result:ResultKind::Int},
            ScopedWordStore|ScopedWordWait|ScopedWordWake => Signature {arguments:&[ArgKind::ScopedWordAccess,ArgKind::Int],result:ResultKind::Int},
            ScopedWordCas => Signature {arguments:&[ArgKind::ScopedWordAccess,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            BufWrite | AtomicStore => Signature {arguments:&[ArgKind::Owned,ArgKind::Int,ArgKind::Int],result:ResultKind::Void},
            BufRead | AtomicFetchAdd => Signature {arguments:&[ArgKind::Owned,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            BufLen => Signature {arguments:&[ArgKind::Owned],result:ResultKind::Int},
            FreeBuf => Signature {arguments:&[ArgKind::Owned],result:ResultKind::Void},
            StrLen | Crc32c | FileSize | StrHash64 => Signature {arguments:&[ArgKind::Str],result:ResultKind::Int},
            StrEq | StrStartsWith | StrEndsWith | StrContains | StrEqIgnoreCase => Signature {arguments:&[ArgKind::Str,ArgKind::Str],result:ResultKind::Bool},
            StrFind => Signature {arguments:&[ArgKind::Str,ArgKind::Str],result:ResultKind::Int},
            StrByteAt | StrParseInt | StrCountByte => Signature {arguments:&[ArgKind::Str,ArgKind::Int],result:ResultKind::Int},
            StrIsAscii | Utf8IsValid | FileExists => Signature {arguments:&[ArgKind::Str],result:ResultKind::Bool},
            Fnv1a64 => Signature {arguments:&[ArgKind::Hashable],result:ResultKind::Int},
            ConstantTimeEq => Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Bool},
            PrintJsonKvInt => Signature {arguments:&[ArgKind::Str,ArgKind::Int],result:ResultKind::Void},
            PrintJsonKvStr => Signature {arguments:&[ArgKind::Str,ArgKind::Str],result:ResultKind::Void},
            WriteFile => Signature {arguments:&[ArgKind::Str,ArgKind::Str],result:ResultKind::Bool},
            ClockNs | Rdtsc | GetPid => Signature {arguments:&[],result:ResultKind::Int},
            BlackBox => Signature {arguments:&[ArgKind::Any],result:ResultKind::Argument(0)},
            AssertEq | AssertNe => Signature {arguments:&[ArgKind::Any,ArgKind::Any],result:ResultKind::Void},
            Fma => Signature {arguments:&[ArgKind::Float,ArgKind::Float,ArgKind::Float],result:ResultKind::Float},
            Fsqrt | RsqrtFast | Fabs | Ffloor | Fceil | Ftrunc | Fround => Signature {arguments:&[ArgKind::Float],result:ResultKind::Float},
            FloatToBits | FloatToInt => Signature {arguments:&[ArgKind::Float],result:ResultKind::Int},
            BitsToFloat | IntToFloat => Signature {arguments:&[ArgKind::Int],result:ResultKind::Float},
            EytzingerSearch => Signature {arguments:&[ArgKind::ArrayOrSlice,ArgKind::Int],result:ResultKind::Int},
            StrParseFloat => Signature {arguments:&[ArgKind::Str],result:ResultKind::Float},
            SliceFromArray => Signature {arguments:&[ArgKind::Array,ArgKind::Int],result:ResultKind::Slice},
            SliceFromBuf => Signature {arguments:&[ArgKind::Owned,ArgKind::Int],result:ResultKind::Slice},
            SliceLen | SliceSum { .. } => Signature {arguments:&[ArgKind::Slice],result:ResultKind::Int},
            SliceGet { .. } => Signature {arguments:&[ArgKind::Slice,ArgKind::Int],result:ResultKind::Int},
            SliceSet { .. } => Signature {arguments:&[ArgKind::Slice,ArgKind::Int,ArgKind::Word],result:ResultKind::Void},
            Fmin | Fmax | Copysign => Signature {arguments:&[ArgKind::Float,ArgKind::Float],result:ResultKind::Float},
            AtomicLoad => Signature {arguments:&[ArgKind::Owned,ArgKind::Int],result:ResultKind::Int},
            AtomicCas => Signature {arguments:&[ArgKind::Owned,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            BufCopy => Signature {arguments:&[ArgKind::Owned,ArgKind::Int,ArgKind::Owned,ArgKind::Int,ArgKind::Int],result:ResultKind::Void},
            BufFill => Signature {arguments:&[ArgKind::Owned,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Void},
            BytesAsStr => Signature {arguments:&[ArgKind::ByteSlice {mutable:false}],result:ResultKind::Str},
            StrSlice => Signature {arguments:&[ArgKind::Str,ArgKind::Int,ArgKind::Int],result:ResultKind::Str},
            StrTrim => Signature {arguments:&[ArgKind::Str],result:ResultKind::Str},
            FatPtrRawPtr | FatPtrRawLen => Signature {arguments:&[ArgKind::FatPtr],result:ResultKind::Int},
            FatPtrMake => Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Fat},
            SliceSubslice { .. } => Signature {arguments:&[ArgKind::Slice,ArgKind::Int,ArgKind::Int],result:ResultKind::Slice},
            DeviceClaim => Signature {arguments:&[ArgKind::Int],result:ResultKind::Device},
            DeviceRelease => Signature {arguments:&[ArgKind::Device],result:ResultKind::Void},
            MmioRead => Signature {arguments:&[ArgKind::Device,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            MmioWrite => Signature {arguments:&[ArgKind::Device,ArgKind::Int,ArgKind::Int,ArgKind::Int],result:ResultKind::Void},
            DmaAlloc => Signature {arguments:&[ArgKind::Int],result:ResultKind::Dma},
            DmaRead => Signature {arguments:&[ArgKind::Dma,ArgKind::Int,ArgKind::Int],result:ResultKind::Int},
            DmaWrite => Signature {arguments:&[ArgKind::Dma,ArgKind::Int,ArgKind::Int],result:ResultKind::Void},
            DmaSubmit => Signature {arguments:&[ArgKind::Dma],result:ResultKind::Flight},
            DmaComplete => Signature {arguments:&[ArgKind::Flight],result:ResultKind::Dma},
            DmaFree => Signature {arguments:&[ArgKind::Dma],result:ResultKind::Void},
            IrqClaim => Signature {arguments:&[ArgKind::Int],result:ResultKind::Irq},
            IrqRelease => Signature {arguments:&[ArgKind::Irq],result:ResultKind::Void},
            IrqEnable => Signature {arguments:&[ArgKind::Irq,ArgKind::Int],result:ResultKind::Void},
            IrqDisable => Signature {arguments:&[ArgKind::Irq,ArgKind::Int],result:ResultKind::Void},
            IrqAck => Signature {arguments:&[ArgKind::Irq],result:ResultKind::Void},
            IrqPending => Signature {arguments:&[ArgKind::Irq],result:ResultKind::Int},
            // Phase-2 deterministic cooperative scheduler (`std.sched`)
            SchedSpawn => Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Future},
            SchedPoll | SchedValue => Signature {arguments:&[ArgKind::Ref],result:ResultKind::Int},
            SchedYield | SchedRun => Signature {arguments:&[],result:ResultKind::Int},
            SchedSelect2 => Signature {arguments:&[ArgKind::Ref,ArgKind::Ref],result:ResultKind::Int},
            SchedSelect3 => Signature {arguments:&[ArgKind::Ref,ArgKind::Ref,ArgKind::Ref],result:ResultKind::Int},
            SchedFree => Signature {arguments:&[ArgKind::Any],result:ResultKind::Void},
            SchedCancel => Signature {arguments:&[ArgKind::Any],result:ResultKind::Future},
            ChanCreate => Signature {arguments:&[],result:ResultKind::Chan},
            ChanSend => Signature {arguments:&[ArgKind::Ref,ArgKind::Int],result:ResultKind::Int},
            ChanReceive => Signature {arguments:&[ArgKind::Ref],result:ResultKind::Int},
            ChanClose => Signature {arguments:&[ArgKind::Any],result:ResultKind::Chan},
            ChanFree => Signature {arguments:&[ArgKind::Any],result:ResultKind::Void},
            IoFuture => Signature {arguments:&[ArgKind::Int],result:ResultKind::Future},
            IrqFuture => Signature {arguments:&[ArgKind::Irq],result:ResultKind::Future},
            SchedIoPoll => Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            // Phase-6 deterministic multi-core parallel primitives
            SchedMmap => Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            SchedFork | SchedWait | SchedWorkers => Signature {arguments:&[],result:ResultKind::Int},
            SchedLoad => Signature {arguments:&[ArgKind::Int],result:ResultKind::Int},
            SchedStore => Signature {arguments:&[ArgKind::Int,ArgKind::Int],result:ResultKind::Void},
        }
    }
}
impl ArgKind {
    pub fn accepts_type(self,t:&crate::ast::Type)->bool {
        use crate::ast::Type;
        match self {
            Self::Int=>t.is_int()||matches!(t,Type::Enum(_)),Self::Bool=>matches!(t,Type::Bool),Self::Float=>t.is_float(),
            Self::Str=>matches!(t,Type::Str),Self::Array=>matches!(t,Type::Array(..)),
            Self::ByteSlice {mutable:write}=>matches!(t,Type::Slice {elem,mutable} if matches!(elem.as_ref(),Type::BitInt {signed:false,bits:8}) && (!write||*mutable)),
            Self::Owned=>matches!(t,Type::OwnedBuf),Self::Mapped=>matches!(t,Type::MappedPages),Self::ScopedWord=>matches!(t,Type::ScopedFutexWord),Self::ScopedWordAccess=>matches!(t,Type::ScopedFutexWord|Type::ScopedFutexParticipant),Self::PageAccess=>matches!(t,Type::Enum(name) if name=="PageAccess"),Self::PageAdvice=>matches!(t,Type::Enum(name) if name=="PageAdvice"),Self::Slice=>matches!(t,Type::Slice {..}),
            Self::Device=>matches!(t,Type::DeviceCap(_)),Self::Irq=>matches!(t,Type::IrqCap(_)),Self::Dma=>matches!(t,Type::DmaBuf),Self::Flight=>matches!(t,Type::DmaInFlight),
            Self::Any=>true,Self::ArrayOrSlice=>matches!(t,Type::Array(..)|Type::Slice {..}),
            Self::Word=>t.is_int()||t.is_float()||matches!(t,Type::Bool|Type::Enum(_)),
            Self::FatPtr=>matches!(t,Type::Str|Type::Slice {..}|Type::Ref(_)),Self::Hashable=>t.is_int()||matches!(t,Type::Str),
            Self::Sret=>matches!(t,Type::Sret(_)),Self::Ref=>matches!(t,Type::Ref(_)),
            Self::Sized=>matches!(t,Type::Str|Type::Slice {..}|Type::Array(..)|Type::OwnedBuf|Type::MappedPages),
            Self::NominalStruct=>matches!(t,Type::Struct(_)),
            // Same scalar set the frontend accepts for `&x` (int, float, bool, future, chan).
            Self::Scalar=>t.is_int()||t.is_float()||matches!(t,Type::Bool|Type::Future(..)|Type::Chan(..)),
        }
    }
}

/// Width/ABI contract for a scalar group member. Every operand and the result
/// is one 64-bit two's-complement `int` word. Narrow `BitInt` values are not
/// width-checked by the verifier today; see `benchmarks/p1_schemas_scalar.md`.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum WordAbi { Int64 }

/// Complete explicit schema for the scalar arithmetic/bit group (P1, first slice).
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct ScalarSchema {
    pub operands: &'static [ArgKind],
    pub result: ResultKind,
    pub pure: bool,
    pub width: WordAbi,
}

/// Members of the first P1 slice. Anything not listed has no scalar schema.
pub(crate) const SCALAR_GROUP: &[StdFn] = &[
    StdFn::Min, StdFn::Max, StdFn::Pow, StdFn::Gcd, StdFn::Lcm, StdFn::DivCeil,
    StdFn::WrappingAdd, StdFn::WrappingMul, StdFn::SaturatingAdd, StdFn::SaturatingSub,
    StdFn::Rotl, StdFn::Rotr, StdFn::BitGet, StdFn::BitSet, StdFn::BitClear, StdFn::BitToggle,
];

impl StdFn {
    /// Fail-closed: `None` means the variant has no explicit scalar schema.
    pub fn scalar_schema(self) -> Option<ScalarSchema> {
        if !SCALAR_GROUP.contains(&self) { return None; }
        Some(ScalarSchema {
            operands: &[ArgKind::Int, ArgKind::Int],
            result: ResultKind::Int,
            pure: self.is_pure(),
            width: WordAbi::Int64,
        })
    }
}

/// Explicit schema for the string/slice/array group (P1 slice 3).
///
/// Operands are checked against `operands` (positional, after `arity`). `pure` is
/// `false` when the member mutates memory reachable from `writes_operand0`.
/// `cross_target` is `true` only where an AArch64/RISC-V lowering exists; every
/// other member is rejected for cross targets with a named E0902.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct GroupSchema {
    pub arity: Arity,
    pub operands: &'static [ArgKind],
    pub result: ResultKind,
    pub pure: bool,
    pub writes_operand0: bool,
    pub cross_target: bool,
    /// `false`: no native x86-64 lowering exists; the verifier rejects with E0902.
    pub x86_native: bool,
}

/// Members of the Sret/Ref group (P1 phase 5). Every variant is listed by `group_schema`.
/// Read by the cfg(test) coverage tests only; the schema itself is `group_schema`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const SRET_REF_FAMILIES: &[&str] = &["SretBorrow", "SretStore", "SharedBorrow", "SharedRead"];

/// Members of the fat-pointer group (P1 slice: Fat). `FatPtrRawPtr` / `FatPtrRawLen` read a
/// `str`/slice/ref word, `FatPtrMake` builds one. Not in `page_sir_supported` (sir_verify.rs),
/// so every cross-target admission is rejected: the member gate reports it by name.
/// Read by the cfg(test) coverage tests only; the schema itself is `group_schema`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FAT_PTR_FAMILIES: &[&str] = &["FatPtrRawPtr", "FatPtrRawLen", "FatPtrMake"];

/// Members of the float group (P1 Float slice): unary/binary/ternary float ops and the
/// Int<->Float conversions. None is in `page_sir_supported`, so AArch64/RISC-V reject them
/// by name. `Fma` is not in `x86_runtime_supported`, so x86-64 rejects it too (pre-existing).
/// Read by the cfg(test) coverage tests only; the schema itself is `group_schema`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const FLOAT_FAMILIES: &[&str] = &[
    "Fabs", "Ffloor", "Fceil", "Ftrunc", "Fround", "Fmin", "Fmax", "Copysign", "Fma",
    "Fsqrt", "RsqrtFast", "FloatToBits", "BitsToFloat", "IntToFloat", "FloatToInt",
];

/// Members of the Buf/Mapped group (P1 Buf/Mapped slice; design: benchmarks/p1_buf_mapped_design.md).
/// Nine owner (`OwnedBuf`) members and thirteen page-mapping (`MappedPages`) members. Read by the
/// cfg(test) coverage tests only; the schema itself is `group_schema`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const BUF_MAPPED_FAMILIES: &[&str] = &[
    "AllocBuf", "EmptyBuf", "TryResizeBuf", "FreeBuf", "BufLen", "BufRead", "BufWrite", "BufCopy", "BufFill",
    "MapPages", "ProtectPages", "UnmapPages", "DropEmptyMappedPages", "MappedLen", "MappedRead", "MappedWrite",
    "AdvisePages", "Msync", "Mincore", "Mlock", "Munlock", "Mlock2",
];


/// Members of the Host scalar slice (P1 Host slice): every Host member whose operands are only
/// `Int`/`Str` and whose result is `Int`/`Str`, in `ALL` order. Read by the cfg(test) coverage tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const HOST_SCALAR_FAMILIES: &[&str] = &[
    "HostCreateNew", "HostRenameNew", "HostEnvCount", "HostEnvAt", "HostArgCount", "HostArgAt",
    "HostOpen", "HostReadByte", "HostWriteByte", "HostClose", "HostSignal", "HostPollOne",
    "HostSocketOpen", "HostSocketOpen6", "HostSocketError", "HostSocketDisconnect",
    "HostSocketConnect", "HostSocketBind", "HostSocketConnect6", "HostSocketMulticast",
    "HostSocketBind6", "HostSocketListen", "HostSocketShutdown", "HostSocketNonblocking",
    "HostSocketAccept", "HostSocketPair", "HostXattrRemove", "HostXattrPathRemove",
    "HostXattrLpathRemove", "HostInotifyOpen", "HostInotifyAdd", "HostInotifyRemove",
    "HostTimerfdCreate", "HostTimerfdSettime", "HostEpollOpen", "HostEpollCtl", "HostMemfdCreate",
    "HostFdDup3", "HostFdPipe", "HostFdDup", "HostFdSync", "HostFdDataSync", "HostMemfdGetSeals",
    "HostMemfdAddSeal", "HostEventfdOpen", "HostPidfdOpen", "HostPidfdSendSignal",
    "HostSocketOption", "HostSocketTimeout", "HostSocketMulticastInterface", "HostSocketIpOption",
    "HostChmod", "HostMkdir", "HostRemove", "HostRename", "HostOpenDir", "HostSymlink",
    "HostLinkat", "HostGetpriority", "HostIoprioGet", "HostSchedGetscheduler",
    "HostSchedGetPriorityMin", "HostSchedGetPriorityMax", "HostSigsuspend", "HostSigtimedwait",
    "HostSigqueue", "HostTgSigqueue", "HostSignalfd", "HostTgkill", "HostSchedYield",
    "HostSchedSetparam", "HostSchedSetscheduler", "HostSchedSetaffinity", "HostFallocate",
    "HostFadvise64", "HostSyncFileRange", "HostSyncfs", "HostFlock", "HostSendfile",
    "HostCopyFileRange", "HostSplice", "HostTee", "HostSetpgid", "HostSetsid", "HostSetpriority",
    "HostSetrlimit", "HostReadahead", "HostOpenat2", "HostPidfdGetfd", "HostUtime", "HostUtimes",
    "HostFutimesat", "HostClockSleep", "HostNanosleep", "HostMembarrier", "HostSessionQuery",
    "HostGroupsCount", "HostAccess", "HostFaccessat", "HostFaccessat2", "HostFchmod",
    "HostFchmodat", "HostFchown", "HostFchownat", "HostLchown", "HostMkdirat", "HostTruncatePath",
    "HostSeek", "HostTruncate",
];

/// Members of the Host non-scalar slice (P1 Host ByteSlice slice): the 68 Host members that are not in
/// `HOST_SCALAR_FAMILIES`: 67 with a `ByteSlice` operand and `HostIdentity` (Int -> Int). Read by the
/// cfg(test) coverage tests only; the schema itself is `group_schema`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const HOST_NON_SCALAR_FAMILIES: &[&str] = &[
    "HostCapget", "HostClockRead", "HostClockRes", "HostEpollPwait", "HostEpollPwait2",
    "HostEpollWait", "HostFstat", "HostFstatat", "HostFstatfs", "HostGetcpu", "HostGetcwd",
    "HostGetrandom", "HostGroups", "HostLstat", "HostPollMany", "HostPread", "HostPreadv",
    "HostPreadv2", "HostPselect", "HostPwrite", "HostPwritev", "HostPwritev2", "HostRead",
    "HostReadDir", "HostReadlink", "HostReadv2", "HostResIds", "HostRlimit", "HostRun", "HostRunAt",
    "HostRusage", "HostSchedGetattr", "HostSchedGetparam", "HostSchedRrGetInterval",
    "HostSchedSetattr", "HostSigProcmask", "HostSigpending", "HostSocketLocal", "HostSocketPeer",
    "HostSocketRecv", "HostSocketRecvFrom", "HostSocketRecvMmsg", "HostSocketRecvMsg",
    "HostSocketSend", "HostSocketSendMmsg", "HostSocketSendMsg", "HostSocketSendTo", "HostStatfs",
    "HostStatx", "HostSysinfo", "HostTimerfdGettime", "HostTimes", "HostUname", "HostUtimensat",
    "HostVmsplice", "HostWaitid", "HostWrite", "HostWritev2", "HostXattrGet", "HostXattrList",
    "HostXattrLpathGet", "HostXattrLpathList", "HostXattrLpathSet", "HostXattrPathGet",
    "HostXattrPathList", "HostXattrPathSet", "HostXattrSet", "HostIdentity",
];

/// Members of the string/slice/array group. Every variant of this family
/// is listed by `group_schema`; anything else returns `None` (fail-closed).
/// Read by the cfg(test) coverage tests only; the schema itself is `group_schema`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const STR_SLICE_ARRAY_FAMILIES: &[&str] = &[
    "StrEq", "StrEqIgnoreCase", "StrStartsWith", "StrEndsWith", "StrContains", "StrFind",
    "StrByteAt", "StrCountByte", "StrSlice", "StrTrim", "StrHash64", "StrParseInt", "StrParseFloat",
    "SliceFromBuf", "SliceFromArray", "SliceGet", "SliceSet", "SliceLen", "SliceSum", "SliceSubslice",
    "ArrayContains", "ArrayCount", "ArraySum", "ArrayMin", "ArrayMax", "ArraySort", "ArrayReverse",
    "BinarySearch", "DotProduct",
];

impl StdFn {
    /// Fail-closed: `None` means the variant is outside the string/slice/array group.
    pub fn group_schema(self) -> Option<GroupSchema> {
        use ArgKind as A;
        use ResultKind as R;
        use StdFn::*;
        let mk = |arity: Arity, operands: &'static [ArgKind], result: ResultKind, writes: bool, cross: bool| {
            Some(GroupSchema {
                arity,
                operands,
                result,
                pure: !writes && self.is_pure(),
                writes_operand0: writes,
                cross_target: cross,
                x86_native: !matches!(self, ArrayContains | ArrayCount | ArraySort | ArrayReverse | BinarySearch),
            })
        };
        match self {
            StrEq | StrEqIgnoreCase | StrStartsWith | StrEndsWith | StrContains =>
                mk(Arity::Exact(2), &[A::Str, A::Str], R::Bool, false, false),
            StrFind => mk(Arity::Exact(2), &[A::Str, A::Str], R::Int, false, false),
            StrByteAt | StrCountByte => mk(Arity::Exact(2), &[A::Str, A::Int], R::Int, false, false),
            StrSlice => mk(Arity::Exact(3), &[A::Str, A::Int, A::Int], R::Str, false, false),
            StrTrim => mk(Arity::Exact(1), &[A::Str], R::Str, false, false),
            StrHash64 => mk(Arity::Exact(1), &[A::Str], R::Int, false, false),
            StrParseInt => mk(Arity::OneOf(1, 2), &[A::Str, A::Int], R::Int, false, false),
            StrParseFloat => mk(Arity::Exact(1), &[A::Str], R::Float, false, false),
            SliceFromBuf => mk(Arity::Exact(2), &[A::Owned, A::Int], R::Slice, false, false),
            SliceFromArray => mk(Arity::Exact(2), &[A::Array, A::Int], R::Slice, false, true),
            SliceGet { elem_size, signed, bits, is_f32 } => mk(
                Arity::Exact(2),
                &[A::Slice, A::Int],
                if is_f32 { R::Float } else { R::Int },
                false,
                elem_size == 8 && signed && bits == 64 && !is_f32,
            ),
            SliceSet { elem_size, is_f32 } => mk(
                Arity::Exact(3),
                &[A::Slice, A::Int, A::Word],
                R::Void,
                true,
                elem_size == 8 && !is_f32,
            ),
            SliceLen => mk(Arity::Exact(1), &[A::Slice], R::Int, false, false),
            SliceSum { .. } => mk(Arity::Exact(1), &[A::Slice], R::Int, false, false),
            SliceSubslice { .. } => mk(Arity::Exact(3), &[A::Slice, A::Int, A::Int], R::Slice, false, false),
            ArrayContains => mk(Arity::Exact(2), &[A::Array, A::Any], R::Bool, false, false),
            ArrayCount | BinarySearch => mk(Arity::Exact(2), &[A::Array, A::Any], R::Int, false, false),
            ArraySum | ArrayMin | ArrayMax => mk(Arity::Exact(1), &[A::ArrayOrSlice], R::Int, false, false),
            ArraySort | ArrayReverse => mk(Arity::Exact(1), &[A::Array], R::Void, true, false),
            DotProduct => mk(Arity::Exact(2), &[A::Array, A::Array], R::Int, false, false),
            // Float family (P1 Float slice). Operand kinds match `signature()`. Cross-target: not
            // admitted (absent from `page_sir_supported`). x86-native comes from the table below.
            Fsqrt | RsqrtFast | Fabs | Ffloor | Fceil | Ftrunc | Fround => mk(Arity::Exact(1), &[A::Float], R::Float, false, false),
            Fmin | Fmax | Copysign => mk(Arity::Exact(2), &[A::Float, A::Float], R::Float, false, false),
            Fma => mk(Arity::Exact(3), &[A::Float, A::Float, A::Float], R::Float, false, false),
            FloatToBits | FloatToInt => mk(Arity::Exact(1), &[A::Float], R::Int, false, false),
            BitsToFloat | IntToFloat => mk(Arity::Exact(1), &[A::Int], R::Float, false, false),
            // Buf/Mapped family (P1 Buf/Mapped slice; design D1-D4). `writes_operand0` is false for
            // every member (D1): the flag cannot protect an owner operand, and write safety is the
            // lifetime model. `cross_target` is true only for the seven members that have an
            // AArch64/RISC-V arm and an admission in `page_sir_supported`. Every member is in
            // `x86_runtime_supported`, so `x86_native` is true; the kernel-facing Mapped members are
            // still Linux-only (`linux_only_host`), which the verifier reports separately.
            EmptyBuf => mk(Arity::Exact(0), &[], R::Owned, false, false),
            AllocBuf => mk(Arity::Exact(1), &[A::Int], R::Owned, false, false),
            TryResizeBuf => mk(Arity::Exact(3), &[A::Owned, A::Int, A::Slice], R::Owned, false, false),
            FreeBuf => mk(Arity::Exact(1), &[A::Owned], R::Void, false, false),
            BufLen => mk(Arity::Exact(1), &[A::Owned], R::Int, false, false),
            BufRead => mk(Arity::Exact(3), &[A::Owned, A::Int, A::Int], R::Int, false, false),
            BufWrite => mk(Arity::Exact(3), &[A::Owned, A::Int, A::Int], R::Void, false, false),
            BufCopy => mk(Arity::Exact(5), &[A::Owned, A::Int, A::Owned, A::Int, A::Int], R::Void, false, false),
            BufFill => mk(Arity::Exact(4), &[A::Owned, A::Int, A::Int, A::Int], R::Void, false, false),
            MapPages => mk(Arity::Exact(2), &[A::Int, A::Slice], R::Mapped, false, true),
            ProtectPages => mk(Arity::Exact(3), &[A::Mapped, A::PageAccess, A::Slice], R::Mapped, false, true),
            UnmapPages => mk(Arity::Exact(2), &[A::Mapped, A::Slice], R::Mapped, false, true),
            DropEmptyMappedPages => mk(Arity::Exact(1), &[A::Mapped], R::Void, false, true),
            MappedLen => mk(Arity::Exact(1), &[A::Mapped], R::Int, false, true),
            MappedRead => mk(Arity::Exact(2), &[A::Mapped, A::Int], R::Int, false, true),
            MappedWrite => mk(Arity::Exact(3), &[A::Mapped, A::Int, A::Int], R::Int, false, true),
            AdvisePages => mk(Arity::Exact(2), &[A::Mapped, A::PageAdvice], R::Int, false, false),
            Msync => mk(Arity::Exact(4), &[A::Mapped, A::Int, A::Int, A::Int], R::Int, false, false),
            Mincore => mk(Arity::Exact(4), &[A::Mapped, A::Int, A::Int, A::ByteSlice { mutable: true }], R::Int, false, false),
            Mlock | Munlock => mk(Arity::Exact(3), &[A::Mapped, A::Int, A::Int], R::Int, false, false),
            Mlock2 => mk(Arity::Exact(4), &[A::Mapped, A::Int, A::Int, A::Bool], R::Int, false, false),
            // Fat-pointer family (P1 Fat slice). Pure; x86-64 native. Cross-target: not admitted
            // (absent from `page_sir_supported`), so `cross_target` is false. Operand kinds match
            // `signature()`, so no verifier change.
            FatPtrRawPtr | FatPtrRawLen => mk(Arity::Exact(1), &[A::FatPtr], R::Int, false, false),
            FatPtrMake => mk(Arity::Exact(2), &[A::Int, A::Int], R::Fat, false, false),
            // Sret/Ref family (P1 phase 5). SretStore writes its nominal target (operand 0).
            // SretBorrow lowers on AArch64/RISC-V (codegen arms exist); SharedBorrow and
            // SharedRead have no cross-target arm, so they are explicit E0902 there.
            SretBorrow => mk(Arity::Exact(1), &[A::NominalStruct], R::Sret, false, true),
            SretStore { .. } => mk(Arity::Exact(2), &[A::Sret, A::Any], R::Void, true, true),
            SharedBorrow => mk(Arity::Exact(1), &[A::Scalar], R::Ref, false, false),
            SharedRead { kind } => mk(
                Arity::Exact(1),
                &[A::Ref],
                match kind {
                    crate::stdlib::RefKind::Int => R::Int,
                    crate::stdlib::RefKind::Bool => R::Bool,
                    crate::stdlib::RefKind::Float => R::Float,
                },
                false,
                false,
            ),
            // Host scalar slice (P1 Host slice): Int/Str operands and an Int or Str result, no mutable
            // buffer operand. writes_operand0=false (no member mutates memory through operand 0),
            // cross_target=false (no AArch64/RISC-V arm), x86_native from `x86_runtime_supported`
            // (true for all 109; pinned by tests/host_scalar_schema_tests.rs).
            HostCreateNew | HostMemfdCreate | HostOpenDir => mk(Arity::Exact(1), &[A::Str], R::Int, false, false),
            HostRenameNew | HostXattrPathRemove | HostXattrLpathRemove | HostRename => mk(Arity::Exact(2), &[A::Str,A::Str], R::Int, false, false),
            HostEnvCount | HostArgCount | HostSocketPair | HostSchedYield | HostSetsid | HostGroupsCount => mk(Arity::Exact(0), &[], R::Int, false, false),
            HostEnvAt | HostArgAt => mk(Arity::Exact(1), &[A::Int], R::Str, false, false),
            HostOpen | HostXattrRemove | HostChmod | HostMkdir | HostRemove | HostAccess | HostTruncatePath => mk(Arity::Exact(2), &[A::Str,A::Int], R::Int, false, false),
            HostReadByte | HostClose | HostSocketOpen | HostSocketOpen6 | HostSocketError | HostSocketDisconnect | HostSocketAccept | HostInotifyOpen | HostEpollOpen | HostFdPipe | HostFdDup | HostFdSync | HostFdDataSync | HostMemfdGetSeals | HostPidfdOpen | HostSchedGetscheduler | HostSchedGetPriorityMin | HostSchedGetPriorityMax | HostSigsuspend | HostSyncfs | HostNanosleep | HostMembarrier => mk(Arity::Exact(1), &[A::Int], R::Int, false, false),
            HostWriteByte | HostSignal | HostSocketListen | HostSocketShutdown | HostSocketNonblocking | HostInotifyRemove | HostTimerfdCreate | HostFdDup3 | HostMemfdAddSeal | HostEventfdOpen | HostPidfdSendSignal | HostGetpriority | HostIoprioGet | HostSignalfd | HostSchedSetparam | HostSchedSetaffinity | HostFlock | HostSetpgid | HostPidfdGetfd | HostClockSleep | HostSessionQuery | HostFchmod | HostTruncate => mk(Arity::Exact(2), &[A::Int,A::Int], R::Int, false, false),
            HostPollOne | HostSocketConnect | HostSocketBind | HostSocketOption | HostSocketTimeout | HostSocketMulticastInterface | HostSigtimedwait | HostSigqueue | HostTgkill | HostSchedSetscheduler | HostSetpriority | HostSetrlimit | HostReadahead | HostFchown | HostSeek => mk(Arity::Exact(3), &[A::Int,A::Int,A::Int], R::Int, false, false),
            HostSocketConnect6 | HostSocketMulticast | HostSocketBind6 | HostCopyFileRange | HostSplice => mk(Arity::Exact(5), &[A::Int,A::Int,A::Int,A::Int,A::Int], R::Int, false, false),
            HostInotifyAdd | HostUtime | HostLchown | HostMkdirat => mk(Arity::Exact(3), &[A::Str,A::Int,A::Int], R::Int, false, false),
            HostTimerfdSettime | HostEpollCtl | HostSocketIpOption | HostTgSigqueue | HostFallocate | HostFadvise64 | HostSyncFileRange | HostSendfile | HostTee => mk(Arity::Exact(4), &[A::Int,A::Int,A::Int,A::Int], R::Int, false, false),
            HostSymlink => mk(Arity::Exact(3), &[A::Str,A::Str,A::Int], R::Int, false, false),
            HostLinkat => mk(Arity::Exact(5), &[A::Str,A::Str,A::Int,A::Int,A::Int], R::Int, false, false),
            HostOpenat2 => mk(Arity::Exact(5), &[A::Int,A::Str,A::Int,A::Int,A::Int], R::Int, false, false),
            HostUtimes | HostFchownat => mk(Arity::Exact(5), &[A::Str,A::Int,A::Int,A::Int,A::Int], R::Int, false, false),
            HostFutimesat => mk(Arity::Exact(6), &[A::Int,A::Str,A::Int,A::Int,A::Int,A::Int], R::Int, false, false),
            HostFaccessat | HostFaccessat2 | HostFchmodat => mk(Arity::Exact(4), &[A::Str,A::Int,A::Int,A::Int], R::Int, false, false),
            // Host members outside HOST_SCALAR_FAMILIES (P1 Host ByteSlice slice): 67 members with a
            // ByteSlice operand plus HostIdentity (Int -> Int). operands/result = signature(); arity =
            // sir_arity(); writes_operand0 = (operand 0 is a mutable ByteSlice): operand 0 of every other
            // member is Int or Str. cross_target=false: no AArch64/RISC-V arm (grep, codegen_aarch64.rs,
            // codegen_riscv64.rs, sir_verify.rs). Pinned by tests/host_non_scalar_schema_tests.rs.
            HostCapget | HostClockRead | HostClockRes | HostFstat | HostFstatfs | HostGetrandom | HostGroups | HostReadDir | HostResIds | HostRlimit | HostRusage | HostSchedGetattr | HostSchedGetparam | HostSchedRrGetInterval | HostSchedSetattr | HostSocketLocal | HostSocketPeer | HostTimerfdGettime | HostXattrList => mk(Arity::Exact(2), &[A::Int, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostEpollPwait | HostEpollPwait2 => mk(Arity::Exact(4), &[A::Int, A::ByteSlice { mutable: true }, A::Int, A::ByteSlice { mutable: false }], R::Int, false, false),
            HostEpollWait => mk(Arity::Exact(3), &[A::Int, A::ByteSlice { mutable: true }, A::Int], R::Int, false, false),
            HostFstatat | HostReadlink | HostXattrGet => mk(Arity::Exact(3), &[A::Str, A::ByteSlice { mutable: true }, A::Int], R::Int, false, false),
            HostGetcpu | HostGetcwd | HostSigpending | HostSysinfo | HostTimes | HostUname => mk(Arity::Exact(1), &[A::ByteSlice { mutable: true }], R::Int, true, false),
            HostLstat | HostStatfs | HostXattrLpathList | HostXattrPathList => mk(Arity::Exact(2), &[A::Str, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostPollMany => mk(Arity::Exact(3), &[A::ByteSlice { mutable: true }, A::Int, A::Int], R::Int, true, false),
            HostPread => mk(Arity::Exact(5), &[A::Int, A::ByteSlice { mutable: true }, A::Int, A::Int, A::Int], R::Int, false, false),
            HostPreadv | HostSocketRecvMsg => mk(Arity::Exact(4), &[A::Int, A::ByteSlice { mutable: true }, A::ByteSlice { mutable: true }, A::Int], R::Int, false, false),
            HostPreadv2 => mk(Arity::Exact(5), &[A::Int, A::ByteSlice { mutable: true }, A::ByteSlice { mutable: true }, A::Int, A::Int], R::Int, false, false),
            HostPselect => mk(Arity::Exact(2), &[A::ByteSlice { mutable: true }, A::Int], R::Int, true, false),
            HostPwrite => mk(Arity::Exact(5), &[A::Int, A::ByteSlice { mutable: false }, A::Int, A::Int, A::Int], R::Int, false, false),
            HostPwritev | HostSocketSendMmsg | HostSocketSendMsg => mk(Arity::Exact(4), &[A::Int, A::ByteSlice { mutable: false }, A::ByteSlice { mutable: false }, A::Int], R::Int, false, false),
            HostPwritev2 => mk(Arity::Exact(5), &[A::Int, A::ByteSlice { mutable: false }, A::ByteSlice { mutable: false }, A::Int, A::Int], R::Int, false, false),
            HostRead | HostSocketRecv => mk(Arity::Exact(4), &[A::Int, A::ByteSlice { mutable: true }, A::Int, A::Int], R::Int, false, false),
            HostReadv2 => mk(Arity::Exact(3), &[A::Int, A::ByteSlice { mutable: true }, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostRun => mk(Arity::Exact(5), &[A::Str, A::ByteSlice { mutable: false }, A::Int, A::Int, A::Int], R::Int, false, false),
            HostRunAt | HostUtimensat => mk(Arity::Exact(4), &[A::Int, A::Str, A::ByteSlice { mutable: false }, A::Int], R::Int, false, false),
            HostSigProcmask => mk(Arity::Exact(3), &[A::Int, A::Int, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostSocketRecvFrom => mk(Arity::Exact(5), &[A::Int, A::ByteSlice { mutable: true }, A::Int, A::Int, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostSocketRecvMmsg => mk(Arity::Exact(4), &[A::Int, A::ByteSlice { mutable: true }, A::ByteSlice { mutable: true }, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostSocketSend | HostWrite => mk(Arity::Exact(4), &[A::Int, A::ByteSlice { mutable: false }, A::Int, A::Int], R::Int, false, false),
            HostSocketSendTo => mk(Arity::Exact(5), &[A::Int, A::ByteSlice { mutable: false }, A::Int, A::Int, A::ByteSlice { mutable: false }], R::Int, false, false),
            HostStatx => mk(Arity::Exact(4), &[A::Str, A::ByteSlice { mutable: true }, A::Int, A::Int], R::Int, false, false),
            HostVmsplice => mk(Arity::Exact(3), &[A::Int, A::ByteSlice { mutable: false }, A::Int], R::Int, false, false),
            HostWaitid => mk(Arity::Exact(4), &[A::Int, A::Int, A::Int, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostWritev2 => mk(Arity::Exact(3), &[A::Int, A::ByteSlice { mutable: false }, A::ByteSlice { mutable: false }], R::Int, false, false),
            HostXattrLpathGet | HostXattrPathGet => mk(Arity::Exact(3), &[A::Str, A::Str, A::ByteSlice { mutable: true }], R::Int, false, false),
            HostXattrLpathSet | HostXattrPathSet => mk(Arity::Exact(4), &[A::Str, A::Str, A::ByteSlice { mutable: false }, A::Int], R::Int, false, false),
            HostXattrSet => mk(Arity::Exact(4), &[A::Str, A::ByteSlice { mutable: false }, A::Int, A::Int], R::Int, false, false),
            HostIdentity => mk(Arity::Exact(1), &[A::Int], R::Int, false, false),
            _ => None,
        }
    }

    /// Element shape of slice members: lanes are 1, 2, 4 or 8 bytes; the logical
    /// width `bits` is 1..=8*elem_size (a narrow BitInt lane such as `u23` in a
    /// 4-byte lane is valid: values are stored masked); `f32` lanes are exactly 4 bytes.
    /// Anything else is rejected (ABI int64 words).
    pub fn slice_element_shape_ok(self) -> bool {
        let lane_ok = |elem_size: u8, bits: u8| {
            matches!(elem_size, 1 | 2 | 4 | 8) && (1..=elem_size.saturating_mul(8)).contains(&bits)
        };
        match self {
            // f32 loads ignore `bits` (the result is a float word), matching sir_verify:
            // only the 4-byte lane is checked. Integer loads need a logical width.
            StdFn::SliceGet { elem_size, bits, is_f32, .. } => {
                if is_f32 {
                    elem_size == 4
                } else {
                    lane_ok(elem_size, bits)
                }
            }
            StdFn::SliceSet { elem_size, is_f32 } => {
                matches!(elem_size, 1 | 2 | 4 | 8) && (!is_f32 || elem_size == 4)
            }
            StdFn::SliceSum { elem_size, bits, .. } => lane_ok(elem_size, bits),
            _ => true,
        }
    }
}

#[cfg(test)]
mod str_slice_array_schema_tests {
    use super::*;

    fn family(func: StdFn) -> String {
        format!("{func:?}").chars().take_while(|c| c.is_ascii_alphanumeric()).collect()
    }

    #[test]
    fn every_listed_family_has_a_variant_in_all_and_every_group_variant_has_a_schema() {
        for name in STR_SLICE_ARRAY_FAMILIES
            .iter()
            .chain(SRET_REF_FAMILIES)
            .chain(FAT_PTR_FAMILIES)
            .chain(FLOAT_FAMILIES)
            .chain(BUF_MAPPED_FAMILIES)
            .chain(HOST_SCALAR_FAMILIES)
            .chain(HOST_NON_SCALAR_FAMILIES)
        {
            assert!(
                ALL.iter().any(|f| family(*f) == *name),
                "family {name} has no variant in ALL"
            );
        }
        let mut covered = 0usize;
        for &func in ALL {
            let fam = family(func);
            let in_family = STR_SLICE_ARRAY_FAMILIES.contains(&fam.as_str())
                || SRET_REF_FAMILIES.contains(&fam.as_str())
                || FAT_PTR_FAMILIES.contains(&fam.as_str())
                || FLOAT_FAMILIES.contains(&fam.as_str())
                || BUF_MAPPED_FAMILIES.contains(&fam.as_str())
                || HOST_SCALAR_FAMILIES.contains(&fam.as_str())
                || HOST_NON_SCALAR_FAMILIES.contains(&fam.as_str());
            assert_eq!(
                func.group_schema().is_some(),
                in_family,
                "{func:?}: schema presence must match family membership"
            );
            if in_family {
                covered += 1;
            }
        }
        assert!(
            covered
                >= STR_SLICE_ARRAY_FAMILIES.len()
                    + SRET_REF_FAMILIES.len()
                    + FAT_PTR_FAMILIES.len()
                    + FLOAT_FAMILIES.len()
                    + BUF_MAPPED_FAMILIES.len()
                    + HOST_SCALAR_FAMILIES.len()
                    + HOST_NON_SCALAR_FAMILIES.len()
        );
    }

    #[test]
    fn group_schema_agrees_with_arity_and_signature() {
        for &func in ALL {
            let Some(s) = func.group_schema() else { continue };
            assert_eq!(s.arity, func.sir_arity(), "{func:?} arity");
            assert_eq!(s.operands, func.signature().arguments, "{func:?} operands");
            assert_eq!(s.result, func.signature().result, "{func:?} result");
            // EmptyBuf is the only member with no operands (sir_arity Exact(0)).
            assert!(!s.operands.is_empty() || s.arity == Arity::Exact(0), "{func:?}");
        }
    }

    #[test]
    fn purity_is_false_exactly_for_mutating_members() {
        for &func in ALL {
            let Some(s) = func.group_schema() else { continue };
            assert_eq!(s.pure, !s.writes_operand0 && func.is_pure(), "{func:?}");
            if s.writes_operand0 {
                assert!(
                    matches!(func, StdFn::SliceSet { .. } | StdFn::ArraySort | StdFn::ArrayReverse | StdFn::SretStore { .. }
                        // Host members whose operand 0 is a mutable output buffer (P1 Host ByteSlice slice):
                        // getcpu/getcwd/poll/pselect/sigpending/sysinfo/times/uname write it (sir_effects may_write).
                        | StdFn::HostGetcpu | StdFn::HostGetcwd | StdFn::HostPollMany | StdFn::HostPselect
                        | StdFn::HostSigpending | StdFn::HostSysinfo | StdFn::HostTimes | StdFn::HostUname),
                    "{func:?} writes its first operand"
                );
                assert!(!s.pure, "{func:?}");
            }
        }
    }

    #[test]
    fn cross_target_members_are_exactly_the_lowered_ones() {
        // AArch64 lowers SliceFromArray and SliceGet/SliceSet(8-byte); RISC-V lowers
        // SliceGet/SliceSet(8-byte) and SliceFromArray only with local array storage
        // (checked at SIR level in tests). Sret pair (P1 phase 5): arms exist in
        // codegen_aarch64.rs and codegen_riscv64.rs.
        // SharedBorrow/SharedRead have no cross-target arm. Fat members are not in the verifier's
        // `page_sir_supported` admission list, so they are not cross-target either (the codegen
        // arms are unreachable on AArch64/RISC-V). Buf/Mapped: the seven admitted Mapped members
        // have arms in codegen_aarch64.rs and codegen_riscv64.rs (`emit_page_runtime_call`, and the
        // inline `DropEmptyMappedPages`); the other fifteen Buf/Mapped members have none.
        for &func in ALL {
            let Some(s) = func.group_schema() else { continue };
            let expected = matches!(
                func,
                StdFn::SliceFromArray
                    | StdFn::SliceGet { elem_size: 8, signed: true, bits: 64, is_f32: false }
                    | StdFn::SliceSet { elem_size: 8, is_f32: false }
                    | StdFn::SretBorrow
                    | StdFn::SretStore { .. }
                    | StdFn::MapPages
                    | StdFn::ProtectPages
                    | StdFn::UnmapPages
                    | StdFn::DropEmptyMappedPages
                    | StdFn::MappedLen
                    | StdFn::MappedRead
                    | StdFn::MappedWrite
            );
            assert_eq!(s.cross_target, expected, "{func:?}");
        }
    }

    #[test]
    fn x86_native_is_false_exactly_for_unimplemented_array_members() {
        for &func in ALL {
            let Some(s) = func.group_schema() else { continue };
            let expected = !matches!(
                func,
                StdFn::ArrayContains | StdFn::ArrayCount | StdFn::ArraySort | StdFn::ArrayReverse | StdFn::BinarySearch
            );
            assert_eq!(s.x86_native, expected, "{func:?}");
        }
    }

    #[test]
    fn non_members_have_no_group_schema() {
        for func in [StdFn::Abs, StdFn::Min, StdFn::Clamp, StdFn::Popcnt, StdFn::Print, StdFn::MulHi64] {
            assert!(func.group_schema().is_none(), "{func:?}");
        }
    }

    #[test]
    fn slice_element_shape_rejects_widths_outside_int64_lanes() {
        let get = |elem_size, bits, is_f32| StdFn::SliceGet { elem_size, signed: true, bits, is_f32 };
        assert!(get(8, 64, false).slice_element_shape_ok());
        assert!(get(1, 8, false).slice_element_shape_ok());
        // f32 loads ignore `bits` (storage_contract_tests: SliceGet{4,64,f32} is the correct form).
        assert!(StdFn::SliceGet { elem_size: 4, signed: false, bits: 64, is_f32: true }.slice_element_shape_ok());
        assert!(get(2, 16, false).slice_element_shape_ok());
        assert!(get(4, 32, true).slice_element_shape_ok());
        assert!(!get(3, 24, false).slice_element_shape_ok(), "3-byte lanes");
        assert!(get(4, 23, false).slice_element_shape_ok(), "u23 in a 4-byte lane is valid");
        assert!(!get(8, 0, false).slice_element_shape_ok(), "zero width");
        assert!(!get(4, 33, false).slice_element_shape_ok(), "bits wider than the lane");
        assert!(!get(8, 64, true).slice_element_shape_ok(), "f32 lanes are 4 bytes");
        assert!(StdFn::SliceSet { elem_size: 4, is_f32: true }.slice_element_shape_ok());
        assert!(!StdFn::SliceSet { elem_size: 16, is_f32: false }.slice_element_shape_ok());
        assert!(!StdFn::SliceSum { elem_size: 5, signed: false, bits: 40 }.slice_element_shape_ok());
        assert!(StdFn::SliceSum { elem_size: 4, signed: false, bits: 23 }.slice_element_shape_ok());
    }
}

#[cfg(test)]
mod scalar_schema_tests {
    use super::*;
    use crate::ast::*;

    fn base() -> CompiledProgram {
        crate::compile_to_sir_with_tier("fn main() -> int { return 0 }", OptTier::O0).unwrap()
    }
    fn call(p: &CompiledProgram, func: StdFn, args: Vec<SirExpr>) -> Result<(), crate::diag::Diagnostic> {
        let mut p = p.clone();
        p.funcs[0].body.insert(0, SirStmt::Expr(SirExpr::StdCall { func, args }));
        crate::sir_verify::verify_program(&p).map(|_| ())
    }

    #[test]
    fn scalar_group_schema_is_total_pure_and_matches_arity_and_signature() {
        assert_eq!(SCALAR_GROUP.len(), 16);
        for &func in SCALAR_GROUP {
            let s = func.scalar_schema().unwrap_or_else(|| panic!("{func:?} lacks schema"));
            assert_eq!(s.operands.len(), 2, "{func:?}");
            assert!(func.sir_arity().accepts(2), "{func:?}");
            assert_eq!(s.operands, func.signature().arguments, "{func:?}");
            assert_eq!(s.result, func.signature().result, "{func:?}");
            assert!(s.pure, "{func:?} must be pure");
            assert_eq!(s.width, WordAbi::Int64);
        }
    }

    #[test]
    fn scalar_group_fail_closed_for_non_members() {
        assert!(StdFn::Abs.scalar_schema().is_none());
        assert!(StdFn::Clamp.scalar_schema().is_none());
        assert!(StdFn::Popcnt.scalar_schema().is_none());
    }

    #[test]
    fn scalar_group_positive_int_calls_verify() {
        let p = base();
        for &func in SCALAR_GROUP {
            call(&p, func, vec![SirExpr::Int(7), SirExpr::Int(3)])
                .unwrap_or_else(|e| panic!("{func:?} int operands rejected: {e:?}"));
        }
    }

    #[test]
    fn scalar_group_rejects_bool_operand() {
        let p = base();
        for &func in SCALAR_GROUP {
            for pos in 0..2 {
                let mut a = vec![SirExpr::Int(7), SirExpr::Int(3)];
                a[pos] = SirExpr::Bool(true);
                assert_eq!(call(&p, func, a).unwrap_err().code, "E0901", "{func:?} arg {pos}");
            }
        }
    }

    #[test]
    fn scalar_group_rejects_str_and_float_operands() {
        let p = base();
        for &func in SCALAR_GROUP {
            assert_eq!(call(&p, func, vec![SirExpr::StrId(0), SirExpr::Int(3)]).unwrap_err().code, "E0901", "{func:?} str");
            assert_eq!(call(&p, func, vec![SirExpr::FloatBits(0), SirExpr::Int(3)]).unwrap_err().code, "E0901", "{func:?} float");
        }
    }

    #[test]
    fn scalar_group_rejects_wrong_arity() {
        let p = base();
        for &func in SCALAR_GROUP {
            for n in [0usize, 1, 3] {
                assert_eq!(call(&p, func, vec![SirExpr::Int(1); n]).unwrap_err().code, "E0901", "{func:?}/{n}");
            }
        }
    }
}

#[cfg(test)]
mod narrow_width_tests {
    use super::*;
    use crate::ast::*;

    /// Rotl/Rotr/Min/Max lower to dedicated SIR nodes; every other member is a StdCall.
    fn expr_for(func: StdFn, mut args: Vec<SirExpr>) -> SirExpr {
        let b = args.pop().unwrap();
        let a = args.pop().unwrap();
        match func {
            StdFn::Rotl => SirExpr::Rotl(Box::new(a), Box::new(b)),
            StdFn::Rotr => SirExpr::Rotr(Box::new(a), Box::new(b)),
            StdFn::Min => SirExpr::Min(Box::new(a), Box::new(b)),
            StdFn::Max => SirExpr::Max(Box::new(a), Box::new(b)),
            _ => { args.push(a); args.push(b); SirExpr::StdCall { func, args } }
        }
    }
    fn with_local(ty: Type) -> (CompiledProgram, usize) {
        let mut p = crate::compile_to_sir_with_tier("fn main() -> int { return 0 }", OptTier::O0).unwrap();
        let slot = p.funcs[0].locals.len();
        p.funcs[0].locals.push(LocalSlot { name: "w".into(), ty, qword_count: 1 });
        (p, slot)
    }
    /// Returns the verifier result for `func(args)` evaluated as a statement in `main`.
    fn check(p: &CompiledProgram, init_slot: Option<usize>, func: StdFn, args: Vec<SirExpr>) -> Result<(), crate::diag::Diagnostic> {
        let mut q = p.clone();
        q.funcs[0].body.insert(0, SirStmt::Expr(expr_for(func, args)));
        if let Some(slot) = init_slot {
            q.funcs[0].body.insert(0, SirStmt::Let { slot, init: SirExpr::Int(5) });
        }
        crate::sir_verify::verify_program(&q).map(|_| ())
    }

    #[test]
    fn narrow_bitint_operands_are_rejected_for_every_group_member() {
        for (signed, bits) in [(false, 8u8), (false, 32), (true, 32), (false, 64), (true, 64)] {
            let (p, slot) = with_local(Type::BitInt { signed, bits });
            for &func in SCALAR_GROUP {
                for pos in 0..2 {
                    let mut a = vec![SirExpr::Int(7), SirExpr::Int(3)];
                    a[pos] = SirExpr::Var(slot);
                    let e = check(&p, None, func, a).unwrap_err();
                    assert_eq!(e.code, "E0901", "{func:?} u{bits} arg {pos}");
                    assert!(e.title.contains("BitInt operand is unsupported"), "{func:?} u{bits}: {}", e.title);
                }
            }
        }
    }

    #[test]
    fn normalized_bitint_read_is_accepted_for_every_group_member() {
        // Shapes produced by `@int_cast(int, x)` for a narrow local: unsigned mask
        // and signed sign-extension pair. Both are int-typed for the gate.
        let (p, slot) = with_local(Type::BitInt { signed: false, bits: 8 });
        let mask = SirExpr::Binary {
            op: BinOp::BitAnd,
            lhs: Box::new(SirExpr::Var(slot)),
            rhs: Box::new(SirExpr::Int(255)),
            lhs_iv: Interval::full_i64(),
            rhs_iv: Interval::exact(255),
        };
        let (ps, sslot) = with_local(Type::BitInt { signed: true, bits: 32 });
        let sh = |x: SirExpr| SirExpr::Binary {
            op: BinOp::Shr,
            lhs: Box::new(SirExpr::Binary {
                op: BinOp::Shl,
                lhs: Box::new(x),
                rhs: Box::new(SirExpr::Int(32)),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::exact(32),
            }),
            rhs: Box::new(SirExpr::Int(32)),
            lhs_iv: Interval::full_i64(),
            rhs_iv: Interval::exact(32),
        };
        for &func in SCALAR_GROUP {
            check(&p, Some(slot), func, vec![mask.clone(), SirExpr::Int(3)])
                .unwrap_or_else(|e| panic!("{func:?} unsigned mask rejected: {e:?}"));
            check(&ps, Some(sslot), func, vec![sh(SirExpr::Var(sslot)), SirExpr::Int(3)])
                .unwrap_or_else(|e| panic!("{func:?} signed shift pair rejected: {e:?}"));
        }
    }

    #[test]
    fn int_cast_programs_verify_at_every_tier_for_narrow_widths() {
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            let src = "fn g(a: u8, b: i32) -> int { return @wrap_mul(@int_cast(int, a), 7) + @wrap_add(@int_cast(int, b), 1) }\nfn main() -> int { return g(200, -5) }\n";
            crate::compile_to_sir_with_tier(src, tier)
                .unwrap_or_else(|e| panic!("u8/i32 via int_cast rejected at {tier:?}: {e}"));
        }
    }

    #[test]
    fn full_width_bitint_operands_are_rejected_without_int_cast() {
        for signed in [true, false] {
            let (p, slot) = with_local(Type::BitInt { signed, bits: 64 });
            for &func in SCALAR_GROUP {
                let e = check(&p, Some(slot), func, vec![SirExpr::Var(slot), SirExpr::Int(3)])
                    .unwrap_err();
                assert_eq!(e.code, "E0901", "{func:?} signed={signed}");
            }
        }
    }

    #[test]
    fn constant_narrow_operand_is_rejected_before_fold() {
        // R1: the literal is folded by the frontend before SIR; the rejection
        // happens at the call site, so the 64-bit result 300 is never produced.
        let src = "fn main() -> int {\n    let a: u8 = 200\n    return @wrap_add(a, 100)\n}\n";
        for tier in [OptTier::O0, OptTier::O2] {
            let err = crate::compile_to_sir_with_tier(src, tier)
                .err()
                .unwrap_or_else(|| panic!("constant u8 operand folded at {tier:?}"));
            assert!(err.contains("E0901") && err.contains("BitInt operand is unsupported"), "{err}");
        }
    }

    #[test]
    fn narrow_probe_programs_from_width_audit_are_rejected() {
        // Parameter path: the call survives into SIR, so the verifier gate sees it.
        // Constant-literal operands are folded by the frontend before SIR (residual R1,
        // benchmarks/p1_schemas_scalar.md).
        for expr in [
            "std.math.wrapping_add(a, b)",
            "std.math.saturating_sub(b, a)",
            "std.bits.rotl(a, 3)",
            "std.math.wrapping_mul(a, b)",
        ] {
            let src = format!("fn g(a: u8, b: u8) -> int {{\n    return {expr}\n}}\nfn main() -> int {{\n    return g(200, 100)\n}}\n");
            let err = crate::compile_to_sir_with_tier(&src, OptTier::O0).err()
                .unwrap_or_else(|| panic!("`{expr}` with u8 operands must be rejected"));
            assert!(err.contains("BitInt operand is unsupported"), "`{expr}`: {err}");
        }
    }
}
