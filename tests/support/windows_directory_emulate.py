"""Temporary B0 PE/Win64 directory iteration CPU shim, NOT native Windows evidence.
Requires Unicorn 2.1.4. No production dependency. Explicit failure schedule,
strict Unicode oracle, high HANDLEs, ABI poisoning, resource/side-effect checks.
"""
import hashlib
import json
from pathlib import Path
import struct
import sys
from unicorn import Uc, UC_ARCH_X86, UC_MODE_64, UC_HOOK_CODE, UC_HOOK_INSN
from unicorn.x86_const import *


def run(image, expected):
    uc = Uc(UC_ARCH_X86, UC_MODE_64)
    u16 = lambda p: struct.unpack_from('<H', image, p)[0]
    u32 = lambda p: struct.unpack_from('<I', image, p)[0]
    u64 = lambda p: struct.unpack_from('<Q', image, p)[0]
    pe = u32(0x3c)
    assert image[:2] == b'MZ' and image[pe:pe+4] == b'PE\0\0'
    assert u16(pe+4) == 0x8664 and u16(pe+24) == 0x20b
    opt = pe+24
    base, size = u64(opt+24), u32(opt+56)
    assert base % 4096 == 0 and 0 < size < 512*1024*1024
    uc.mem_map(base, (size+4095) & ~4095)
    uc.mem_write(base, image[:u32(opt+60)])
    for i in range(u16(pe+6)):
        at = opt+u16(pe+20)+i*40
        vs, va, raw_size, raw_at = (u32(at+n) for n in (8,12,16,20))
        assert va+max(vs,raw_size) <= size and raw_at+raw_size <= len(image)
        uc.mem_write(base+va, image[raw_at:raw_at+raw_size])
    stack = 0x2000000000
    uc.mem_map(stack, 4*1024*1024)
    uc.reg_write(UC_X86_REG_RSP, stack+4*1024*1024-8)
    api = 0x7000000000
    uc.mem_map(api, 4096)
    uc.mem_write(api, b'\xc3'*4096)
    read32 = lambda p: struct.unpack('<I', uc.mem_read(p,4))[0]
    read64 = lambda p: struct.unpack('<Q', uc.mem_read(p,8))[0]
    def string(p):
        out = bytearray()
        for _ in range(256):
            ch = uc.mem_read(p,1)[0]
            if ch == 0: return out.decode('ascii')
            out.append(ch); p += 1
        raise AssertionError('unterminated import')
    desc = base+u32(opt+120)
    assert string(base+read32(desc+12)) == 'KERNEL32.dll'
    ilt, iat = base+read32(desc), base+read32(desc+16)
    hooks = {}
    index = 0
    while read64(ilt+index*8):
        name = string(base+read64(ilt+index*8)+2)
        hooks[api+index*16] = name
        uc.mem_write(iat+index*8, struct.pack('<Q', api+index*16))
        index += 1
        assert index <= 32
    assert {'VirtualAlloc','VirtualFree','ExitProcess'} <= set(hooks.values())
    case = expected['case']
    allocations, handles = {}, {}
    next_address, next_handle = 0x3000000000, 0x100000003
    stdout_handle, stderr_handle = 0x100000001, 0x200000002
    streams = {stdout_handle:bytearray(),stderr_handle:bytearray()}
    files = {'ordinary.bin':b'keep'}
    fixture_names = ['данные 😀.bin','empty','plain.txt','junction']
    many_names = [f'file-{i:04}-данные😀.bin' for i in range(900)]
    directories = {'empty','bounds-dir','каталог 😀','many'}
    reparses = {'junction','dangling'}
    exit_code, last_error = None, 0
    stats = dict(allocations=0,frees=0,opens=0,closes=0,queries=0,
                 api_calls=0,syscalls=0,max_handles=0,faults=0,conversions=0)
    def entries(path):
        # Deliberately unsorted names, no sort/normalization contract.
        if path == 'many': return [('.',16),('..',16)]+[(name,32) for name in reversed(many_names)]
        if path == 'каталог 😀': return [('.',16),('..',16)]+[(n,1040 if n=='junction' else 16 if n=='empty' else 32) for n in fixture_names]
        if path=='bounds-dir':return [('one',32)]
        return [('.',16),('..',16)]
    def syscall(uc,data):
        stats['syscalls'] += 1
        raise AssertionError('Linux syscall in Windows image')
    uc.hook_add(UC_HOOK_INSN,syscall,None,1,0,UC_X86_INS_SYSCALL)
    def fail(error):
        nonlocal last_error
        last_error = error;stats['faults'] += 1
        return 0
    def wide(p):
        data=bytearray()
        for i in range(32767):
            pair=bytes(uc.mem_read(p+i*2,2))
            if pair==b'\0\0':return data.decode('utf-16-le',errors='strict')
            data.extend(pair)
        raise AssertionError('unterminated UTF-16 path')
    def owned(p,n):
        return any(start<=p and p+n<=start+extent for start,extent in allocations.items())
    def full_record(name,attrs,next_offset=0):
        raw=name.encode('utf-16-le',errors='surrogatepass');record=bytearray((68+len(raw)+7)&~7)
        struct.pack_into('<I',record,0,next_offset)
        struct.pack_into('<II',record,56,attrs,len(raw))
        record[68:68+len(raw)]=raw
        return record
    def code(uc,address,length,data):
        nonlocal next_address,next_handle,last_error,exit_code
        if address not in hooks:return
        name=hooks[address];rsp=uc.reg_read(UC_X86_REG_RSP)
        assert rsp%16==8,(name,'Win64 stack alignment')
        rcx,rdx,r8,r9=(uc.reg_read(r) for r in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9))
        stats['api_calls']+=1;result=0
        if name=='MultiByteToWideChar':
            assert rcx==65001 and rdx==8 and 0<r9<=131068
            dest,capacity=read64(rsp+40),read64(rsp+48)
            try:converted=bytes(uc.mem_read(r8,r9)).decode('utf-8',errors='strict').encode('utf-16-le')
            except UnicodeError:result=fail(1113)
            else:
                assert b'\0' not in bytes(uc.mem_read(r8,r9));stats['conversions']+=1
                if not dest:
                    assert capacity==0
                    if case=='path_long':result=32767;stats['faults']+=1
                    else:result=len(converted)//2
                elif case=='path_convert_failed':result=fail(1113)
                elif case=='path_convert_mismatch':result=len(converted)//2-1;stats['faults']+=1
                else:
                    assert owned(dest,len(converted)+2) and capacity==len(converted)//2
                    uc.mem_write(dest,converted);result=len(converted)//2
        elif name=='VirtualAlloc':
            assert rcx==0 and rdx in (65536,262144) and r8==0x3000 and r9==4
            if case=='alloc_refused':result=fail(8)
            else:
                result=next_address;next_address+=0x80000
                uc.mem_map(result,rdx);allocations[result]=rdx;stats['allocations']+=1
        elif name=='VirtualFree':
            assert rcx in allocations and rdx==0 and r8==0x8000
            if case=='free_fatal':result=fail(87)
            else:uc.mem_unmap(rcx,allocations.pop(rcx));stats['frees']+=1;last_error=9999;result=1
        elif name=='CreateFileW':
            path=wide(rcx);disposition,flags,template=(read64(rsp+n) for n in (40,48,56))
            assert r8==7 and r9==0 and template==0 and disposition==3
            directory=flags==0x02200000
            assert (directory and rdx==0x81) or (flags==0x80 and rdx==0x80000000)
            if case=='open_denied':fail(5);result=(1<<64)-1
            elif path not in directories and path not in files and path not in reparses:fail(2);result=(1<<64)-1
            else:
                result=next_handle;next_handle+=1;handles[result]=[path,0,directory]
                stats['opens']+=1;stats['max_handles']=max(stats['max_handles'],len(handles))
        elif name=='GetFileType':
            assert rcx in handles
            if case=='type_failed':result=fail(6)
            else:result=3 if case=='non_disk' else 1
        elif name=='CloseHandle':
            assert rcx in handles
            if case in ('close_failed','open_cleanup_fatal'):result=fail(9999)
            else:del handles[rcx];stats['closes']+=1;last_error=9999;result=1
        elif name=='GetFileInformationByHandleEx':
            assert rcx in handles
            path,cursor,directory=handles[rcx];assert directory
            if rdx==9:
                assert r9==8
                attrs=1040 if path in reparses else 16 if path in directories else 32
                tag=0xa0000003 if path in reparses else 0x80000099 if case=='tag_inconsistent' else 0
                uc.mem_write(r8,struct.pack('<II',attrs,tag))
                if case=='tag_failed':result=fail(50)
                elif case=='open_cleanup_fatal':result=fail(5)
                else:result=1
            else:
                assert rdx==14 and r9==65536 and owned(r8,r9)
                assert bytes(uc.mem_read(r8,r9))==bytes(r9),'query scratch not cleared'
                stats['queries']+=1
                if case in ('query_failed','query_partial_failure','query_unsupported'):
                    if case=='query_partial_failure':uc.mem_write(r8,bytes(full_record('partial',32)))
                    result=fail({'query_failed':5,'query_partial_failure':9999,'query_unsupported':50}[case])
                else:
                    listing=entries(path)
                    if cursor>=len(listing):result=fail(18)
                    else:
                        # Independent bounded packing across 64 KiB chunks.
                        chunk=bytearray();records=[]
                        for text,attrs in listing[cursor:]:
                            record=full_record(text,attrs)
                            if len(chunk)+len(record)>65536:break
                            records.append((len(chunk),len(record)));chunk.extend(record)
                        assert records
                        for at,n in records[:-1]:struct.pack_into('<I',chunk,at,n)
                        handles[rcx][1]+=len(records)
                        if case.startswith('bad_'):
                            errors={'bad_next_alignment':(0,71),'bad_next_overlap':(0,8),'bad_next_extent':(0,65536),
                                    'bad_name_odd':(60,1),'bad_name_empty':(60,0),'bad_name_extent':(60,65536)}
                            if case in errors:struct.pack_into('<I',chunk,*errors[case])
                            else:
                                struct.pack_into('<H',chunk,68,{'bad_name_nul':0,'bad_name_slash':47,'bad_name_backslash':92,'bad_name_surrogate':0xd800}[case])
                            stats['faults']+=1
                        uc.mem_write(r8,bytes(chunk));result=1
        elif name=='WideCharToMultiByte':
            assert rcx==65001 and rdx==0x80 and 0<r9<=32734
            dest,capacity,default,used=(read64(rsp+n) for n in (40,48,56,64))
            assert default==used==0
            try:converted=bytes(uc.mem_read(r8,r9*2)).decode('utf-16-le',errors='strict').encode('utf-8')
            except UnicodeError:result=fail(1113)
            else:
                stats['conversions']+=1
                if not dest:assert capacity==0;result=len(converted)
                elif case=='name_convert_failed':result=fail(1113)
                elif case=='name_convert_mismatch':result=len(converted)+1;stats['faults']+=1
                else:
                    assert owned(dest,len(converted)) and capacity==len(converted)
                    uc.mem_write(dest,converted);result=len(converted)
        elif name=='GetLastError':result=last_error
        elif name=='GetStdHandle':result={0xfffffff5:stdout_handle,0xfffffff4:stderr_handle}[rcx&0xffffffff]
        elif name=='WriteFile':
            assert rcx in streams and read64(rsp+40)==0
            streams[rcx].extend(bytes(uc.mem_read(rdx,r8)));uc.mem_write(r9,struct.pack('<I',r8));result=1
        elif name=='ExitProcess':exit_code=rcx&0xffffffff;uc.emu_stop();return
        else:raise AssertionError('unexpected API '+name)
        # Clobber every Win64 volatile register and home slot independently.
        uc.mem_write(rsp+8,b'\xa5'*32)
        for reg in (UC_X86_REG_RCX,UC_X86_REG_RDX,UC_X86_REG_R8,UC_X86_REG_R9,UC_X86_REG_R10,UC_X86_REG_R11):uc.reg_write(reg,0xdeadbeefdeadbeef)
        for reg in (UC_X86_REG_XMM0,UC_X86_REG_XMM1,UC_X86_REG_XMM2,UC_X86_REG_XMM3,UC_X86_REG_XMM4,UC_X86_REG_XMM5):uc.reg_write(reg,0xa5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5)
        uc.reg_write(UC_X86_REG_RAX,result)
    uc.hook_add(UC_HOOK_CODE,code)
    uc.emu_start(base+u32(opt+16),0,count=100000000)
    assert exit_code==expected['exit'],(expected['name'],exit_code,expected['exit'],bytes(streams[stderr_handle]))
    assert not streams[stderr_handle],case
    output=bytes(streams[stdout_handle])
    if case=='listing':
        names=output.split(b'\0');assert names[-1]==b'';names=[n.decode('utf-8',errors='strict') for n in names[:-1]]
        assert len(names)==len(set(names))==4 and set(names)==set(fixture_names)
        assert stats['queries']==2,'EOF must be cached; pending entries must not be skipped'
    elif case=='many':
        at=0;names=[]
        while at<len(output):
            magic,extent,attrs,n,kind,policy=struct.unpack_from('<4sIIIII',output,at)
            assert magic==b'GWD1' and extent==n+24 and at+extent<=len(output) and attrs==32 and kind==policy==1
            names.append(output[at+24:at+extent].decode('utf-8',errors='strict'));at+=extent
        assert len(names)==len(set(names))==900 and set(names)==set(many_names)
        assert stats['queries']>=3,'test must cross 64 KiB query boundary then cache EOF'
    else:assert not output,(case,output)
    if case in ('free_fatal','open_cleanup_fatal'):
        assert len(allocations)==1 and len(handles)==(0 if case=='free_fatal' else 1)
    else:
        assert not allocations,(case,'allocation leak',allocations)
        assert len(handles)==(1 if case=='close_failed' else 0),(case,'HANDLE leak',handles)
    if case.startswith('query_') or case.startswith('bad_') or case.startswith('name_'):assert stats['queries']==1,'terminal errors must latch'
    if case=='slots':assert stats['max_handles']==128 and stats['allocations']==129
    if case=='reuse':assert stats['allocations']==322 and stats['max_handles']==2
    if case=='alloc_refused':assert stats['opens']==0 and stats['allocations']==0
    stats.update(exit=exit_code,remaining_mappings=len(allocations),remaining_handles=len(handles))
    return stats


def main():
    directory=Path(sys.argv[1] if len(sys.argv)>1 else 'tmp_bench/windows_directory/images')
    manifest=json.loads((directory/'manifest.json').read_text())
    assert manifest['schema']=='golda.windows-directory.images.v1' and len(manifest['records'])==272
    assert len({r['name'] for r in manifest['records']})==272
    records=[]
    for expected in manifest['records']:
        assert Path(expected['file']).name==expected['file']
        path=directory/expected['file'];record=dict(expected,sha256=hashlib.sha256(path.read_bytes()).hexdigest())
        record['stats']=run(path.read_bytes(),expected);record['passed']=True;records.append(record)
        print('PASS',expected['name'],record['stats'],flush=True)
    receipt=dict(schema='golda.windows-directory.emulation.v1',native_windows=False,
        coverage='x86 CPU + independently packed FILE_FULL_DIR_INFO and strict Win64 API shims; NOT native Windows',
        manifest_sha256=hashlib.sha256((directory/'manifest.json').read_bytes()).hexdigest(),records=records,passed=True)
    (directory.parent/'emulation.json').write_text(json.dumps(receipt,indent=2)+'\n')
    print('TOTAL',len(records),'PASS; native Windows acceptance remains pending',flush=True)

if __name__=='__main__':main()
