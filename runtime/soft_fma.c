/* Golda binary64 fused multiply-add, RN ties-even, gradual underflow.
 * Integer-only exact superaccumulator. No libc, FP environment or ISA extension.
 * Inputs/return are IEEE bits using the internal SysV helper ABI on both OSes.
 * Every finite value = significand * 2^e with -1074 <= e <= 971.
 * Product fits 106 bits at exponent >= -2148; 68 limbs cover every exact sum.
 * SPDX-License-Identifier: MIT
 */
typedef unsigned long long U;
typedef unsigned __int128 W;
#define N 68
#define SIGN (1ULL<<63)
#define FRAC ((1ULL<<52)-1)
#define INF (0x7ffULL<<52)
#define QNAN (INF|(1ULL<<51))
static __attribute__((always_inline)) inline void insert(U *p,U lo,U hi,int shift){
    int word=shift/64,bit=shift%64;
    p[word]|=lo<<bit;
    if(bit){p[word+1]|=(hi<<bit)|(lo>>(64-bit));p[word+2]|=hi>>(64-bit);}
    else p[word+1]|=hi;
}
__attribute__((section(".text.golda_fma"),noinline))
U golda_soft_fma(U a,U b,U c){
    U ax=a&~SIGN,bx=b&~SIGN,cx=c&~SIGN;
    if(ax>INF)return a|(1ULL<<51);
    if(bx>INF)return b|(1ULL<<51);
    if(cx>INF)return c|(1ULL<<51);
    U sign=(a^b)&SIGN,cs=c&SIGN;
    if(ax==INF||bx==INF){
        if(!ax||!bx)return QNAN;
        if(cx==INF&&sign!=cs)return QNAN;
        return sign|INF;
    }
    if(cx==INF)return c;
    U am=ax&FRAC,bm=bx&FRAC,cm=cx&FRAC;
    int ae=(int)(ax>>52),be=(int)(bx>>52),ce=(int)(cx>>52);
    if(ae)am|=1ULL<<52;if(be)bm|=1ULL<<52;if(ce)cm|=1ULL<<52;
    ae=ae?ae-1075:-1074;be=be?be-1075:-1074;ce=ce?ce-1075:-1074;
    W product=(W)am*bm;
    if(!product&&!cm)return sign&cs;
    U p[N]={0},q[N]={0};
    insert(p,(U)product,(U)(product>>64),ae+be+2148);
    insert(q,cm,0,ce+2148);
    if(sign==cs){
        U carry=0;for(int i=0;i<N;i++){W sum=(W)p[i]+q[i]+carry;p[i]=(U)sum;carry=(U)(sum>>64);}
    }else{
        int cmp=0;for(int i=N-1;i>=0;i--){if(p[i]!=q[i]){cmp=p[i]>q[i]?1:-1;break;}}
        if(!cmp)return 0;
        if(cmp<0){sign=cs;for(int i=0;i<N;i++){U t=p[i];p[i]=q[i];q[i]=t;}}
        U borrow=0;for(int i=0;i<N;i++){W sub=(W)q[i]+borrow;U next=(W)p[i]<sub;p[i]-=(U)sub;borrow=next;}
    }
    int word=N-1;while(word>=0&&!p[word])--word;
    if(word<0)return sign;
    int top=word*64+63-__builtin_clzll(p[word]);
    int shift=top>1126?top-52:1074; /* max(top-52, subnormal ulp) */
    int wi=shift/64,bi=shift%64;
    U sig=p[wi]>>bi;if(bi)sig|=p[wi+1]<<(64-bi);
    int guard_shift=shift-1,gw=guard_shift/64,gb=guard_shift%64;
    U guard=(p[gw]>>gb)&1,sticky=p[gw]&((1ULL<<gb)-1);
    for(int i=0;i<gw;i++)sticky|=p[i];
    if(guard&&(sticky||(sig&1)))++sig;
    if(sig==(1ULL<<53)){sig>>=1;++shift;}
    if(!sig)return sign;
    if(sig<(1ULL<<52))return sign|sig;
    int exponent=shift-2148+52+1023;
    if(exponent>=2047)return sign|INF;
    return sign|((U)exponent<<52)|(sig&FRAC);
}
