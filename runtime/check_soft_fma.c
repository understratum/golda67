/* Optional independent host-libm stress corpus; not a cargo build dependency.
 * NaN payloads are intentionally not compared: the contract leaves them unspecified.
 * SPDX-License-Identifier: MIT
 */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <math.h>
extern unsigned long long golda_soft_fma(unsigned long long,unsigned long long,unsigned long long);
static uint64_t seed=0x464d415f53545253ULL;
static uint64_t next(void){seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;return seed;}
static double num(uint64_t b){double x;memcpy(&x,&b,8);return x;}
static uint64_t bits(double x){uint64_t b;memcpy(&b,&x,8);return b;}
static unsigned long long checked=0;
static int one(uint64_t a,uint64_t b,uint64_t c){uint64_t got=golda_soft_fma(a,b,c),want=bits(fma(num(a),num(b),num(c)));checked++;if(got!=want&&!(isnan(num(got))&&isnan(num(want)))){fprintf(stderr,"mismatch %llx %llx %llx: got %llx expected %llx\n",(unsigned long long)a,(unsigned long long)b,(unsigned long long)c,(unsigned long long)got,(unsigned long long)want);return 1;}return 0;}
int main(void){
 for(int i=0;i<1000000;i++){uint64_t a=next(),b=next(),c=next();if(one(a,b,c))return 1;}
 for(int e=1;e<2047;e++)for(int bit=0;bit<52;bit++){
  uint64_t a=((uint64_t)e<<52)|(1ULL<<bit),b=0x3ff0000000000001ULL;
  double rounded=num(a)*num(b);
  if(one(a,b,bits(-rounded)))return 1;
  if(one(a|1ULL<<63,b,bits(rounded)))return 1;
 }
 uint64_t edge[]={0,1,2,3,0x000fffffffffffffULL,0x0010000000000000ULL,0x3fe0000000000000ULL,0x3ff0000000000000ULL,0x7fefffffffffffffULL,0x7ff0000000000000ULL,0x7ff0000000000001ULL,0x7ff8000000001234ULL};
 for(unsigned a=0;a<24;a++)for(unsigned b=0;b<24;b++)for(unsigned c=0;c<24;c++)if(one(edge[a%12]|((uint64_t)(a/12)<<63),edge[b%12]|((uint64_t)(b/12)<<63),edge[c%12]|((uint64_t)(c/12)<<63)))return 1;
 printf("%llu exact FMA comparisons with independent libm reference: OK\n",checked);
}
