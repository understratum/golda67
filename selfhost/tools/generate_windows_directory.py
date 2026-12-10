#!/usr/bin/env python3
"""Temporary B0 encoding generator, NOT part of Cargo/production compilation.
GNU as/binutils only encode the reviewed bootstrap template; generated programs
call WinAPI directly. Retire template/generator/generated Rust into Golda at R7.
"""
import argparse
import hashlib
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT/'runtime/host/windows_directory_x86.s'
DEST = ROOT/'src/windows_directory_x86.rs'
IMPORTS = {'GetFileType','GetFileInformationByHandle','GetFileInformationByHandleEx','WideCharToMultiByte',
           'GetLastError','MultiByteToWideChar','VirtualAlloc','VirtualFree','CreateFileW',
           'CloseHandle','MoveFileExW','DeleteFileW','RemoveDirectoryW','CreateDirectoryW','ExitProcess',
           'FindFirstFileW','FindNextFileW','FindClose'}
STATES = {'__golda_dir_table':0xb00,'__golda_fd_table':0x200}


def generate():
    with tempfile.TemporaryDirectory(prefix='golda-win-encoding-') as temp:
        obj, raw = Path(temp)/'code.o', Path(temp)/'code.bin'
        subprocess.run(['as','--64',str(SOURCE),'-o',str(obj)],check=True)
        subprocess.run(['objcopy','--only-section=.text','-O','binary',str(obj),str(raw)],check=True)
        symbols = subprocess.check_output(['nm','-S','--defined-only','--numeric-sort',str(obj)],text=True)
        functions = [(name,int(start,16),int(size,16)) for start,size,name in
                     re.findall(r'^([0-9a-f]+) ([0-9a-f]+) T (__rt_host_\w+)$',symbols,re.M)]
        assert len(functions)==3 and sum(n for _,_,n in functions)==len(raw.read_bytes())
        relocs = []
        for line in subprocess.check_output(['objdump','-r',str(obj)],text=True).splitlines():
            fields=line.split()
            if len(fields)!=3 or not fields[0].isalnum() or not fields[1].startswith('R_'): continue
            at,kind,symbol=int(fields[0],16),fields[1],fields[2]
            assert kind=='R_X86_64_PC32' and symbol.endswith('-0x0000000000000004'),line
            symbol=symbol.split('-0x')[0]
            assert symbol in STATES or symbol.removeprefix('__win_') in IMPORTS,symbol
            relocs.append((at,symbol))
        assert len(relocs)==33, len(relocs)
        code=raw.read_bytes()
        for at,_ in relocs:
            assert code[at:at+4] == bytes(4), 'unexpected PC32 addend'
            assert sum(start<=at and at+4<=start+size for _,start,size in functions)==1
        assert len({at for at,_ in relocs})==len(relocs)
        lines=['//! Generated B0 Win64 handle-based directory iteration helpers. DO NOT EDIT bytes by hand.',
               '//! Regenerate/check: python3 selfhost/tools/generate_windows_directory.py [--check]',
               '//! No assembler/generator is invoked by Cargo or Golda executables.',
               '//! Template SHA-256: '+hashlib.sha256(SOURCE.read_bytes()).hexdigest(),
               'use crate::pe64::WinImport;', '',
               'type Helper = (Vec<u8>, Vec<(usize, WinImport)>, Vec<(usize, usize)>);',
               'pub(crate) fn helper(name: &str) -> Helper {',
               '    match name {']
        for name,start,size in functions:
            lines += ['        "'+name+'" => (vec![']
            for i in range(start,start+size,20):
                lines.append('            '+','.join(f'0x{b:02x}' for b in code[i:min(start+size,i+20)])+',')
            lines += ['        ], vec![']
            for at,symbol in relocs:
                if start<=at<start+size and symbol not in STATES:
                    lines.append(f'            ({at-start}, WinImport::{symbol.removeprefix("__win_")}),')
            lines += ['        ], vec![']
            for at,symbol in relocs:
                if start<=at<start+size and symbol in STATES:
                    lines.append(f'            ({at-start}, 0x{STATES[symbol]:x}),')
            lines += ['        ]),']
        lines += ['        _ => unreachable!("Windows helper without verified target support: {name}"),',
                  '    }','}','']
        return '\n'.join(lines)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check',action='store_true')
    args=parser.parse_args()
    text=generate()
    if args.check:
        if not DEST.exists() or DEST.read_text()!=text:
            raise SystemExit('stale Windows directory helper encodings')
        print('Windows directory encodings current')
    else:
        DEST.write_text(text)
        print('Generated',DEST.relative_to(ROOT))

if __name__=='__main__': main()
