//! Instalador de pacotes .txpk (porta de app.c): lê o manifest
//! do tar, confere dependências (libs do sistema + apps
//! instaladas) e extrai para /aplicativos/<id>/ sob demanda.

use crate::ext2;
use crate::heap;
use crate::kstring;
use crate::serial;

#[repr(C)]
struct AppInfo {
    id: [u8; 32],
    name: [u8; 48],
    exec: [u8; 64],
    icon: [u8; 64],
    pkg: [u8; 96],
    version: [u8; 16],
    author: [u8; 32],
    description: [u8; 64],
    deps: [u8; 64],
    present: i32,
}
impl AppInfo {
    const ZERO: Self = AppInfo {
        id: [0; 32],
        name: [0; 48],
        exec: [0; 64],
        icon: [0; 64],
        pkg: [0; 96],
        version: [0; 16],
        author: [0; 32],
        description: [0; 64],
        deps: [0; 64],
        present: 0,
    };
}

fn trim(s: *mut u8) {
    unsafe {
        let mut p = s;
        while *p == b' ' || *p == b'\t' || *p == b'\r' || *p == b'\n' {
            p = p.add(1);
        }
        if p != s {
            let l = kstring::strlen(p);
            kstring::memmove(s, p, l + 1);
        }
        let mut l = kstring::strlen(s);
        while l > 0 {
            let c = *s.add(l - 1);
            if c == b' ' || c == b'\t' || c == b'\r' || c == b'\n' {
                l -= 1;
                *s.add(l) = 0;
            } else {
                break;
            }
        }
    }
}

fn ends_with(s: *const u8, suf: *const u8) -> bool {
    let ls = kstring::strlen(s);
    let lf = kstring::strlen(suf);
    if lf > ls {
        return false;
    }
    kstring::strcmp(unsafe { s.add(ls - lf) }, suf) == 0
}

fn parse_kv_buf(buf: *const u8, len: usize, a: *mut AppInfo) -> i32 {
    unsafe {
        (*a).name[0] = 0;
        (*a).exec[0] = 0;
        (*a).icon[0] = 0;
        (*a).present = 1;
        (*a).version[0] = 0;
        (*a).author[0] = 0;
        (*a).description[0] = 0;
        (*a).deps[0] = 0;
        let mut i = 0usize;
        while i < len {
            let mut line = [0u8; 128];
            let mut li = 0usize;
            while i < len && buf.add(i).read() != b'\n' && li < 127 {
                line[li] = buf.add(i).read();
                li += 1;
                i += 1;
            }
            if i < len && buf.add(i).read() == b'\n' {
                i += 1;
            }
            line[li] = 0;
            trim(line.as_mut_ptr());
            if line[0] == 0 || line[0] == b'#' {
                continue;
            }
            let mut eq: *mut u8 = core::ptr::null_mut();
            for j in 0..li {
                if line[j] == b'=' {
                    eq = line.as_mut_ptr().add(j);
                    break;
                }
            }
            if eq.is_null() {
                continue;
            }
            eq.write(0);
            let k = line.as_mut_ptr();
            let v = eq.add(1);
            trim(k);
            trim(v);
            if kstring::strcmp(k, b"name\0".as_ptr()) == 0 {
                kstring::strncpy((*a).name.as_mut_ptr(), v, (*a).name.len() - 1);
            } else if kstring::strcmp(k, b"exec\0".as_ptr()) == 0
                || kstring::strcmp(k, b"entry\0".as_ptr()) == 0
            {
                kstring::strncpy((*a).exec.as_mut_ptr(), v, (*a).exec.len() - 1);
            } else if kstring::strcmp(k, b"icon\0".as_ptr()) == 0 {
                kstring::strncpy((*a).icon.as_mut_ptr(), v, (*a).icon.len() - 1);
            } else if kstring::strcmp(k, b"version\0".as_ptr()) == 0 {
                kstring::strncpy((*a).version.as_mut_ptr(), v, (*a).version.len() - 1);
            } else if kstring::strcmp(k, b"author\0".as_ptr()) == 0 {
                kstring::strncpy((*a).author.as_mut_ptr(), v, (*a).author.len() - 1);
            } else if kstring::strcmp(k, b"description\0".as_ptr()) == 0 {
                kstring::strncpy(
                    (*a).description.as_mut_ptr(),
                    v,
                    (*a).description.len() - 1,
                );
            } else if kstring::strcmp(k, b"deps\0".as_ptr()) == 0 {
                kstring::strncpy((*a).deps.as_mut_ptr(), v, (*a).deps.len() - 1);
            }
        }
        if (*a).name[0] != 0 {
            0
        } else {
            -1
        }
    }
}

fn mkdir_p(path: *const u8) -> i32 {
    unsafe {
        let mut tmp = [0u8; 128];
        let n = kstring::strlen(path);
        if n >= tmp.len() {
            return -1;
        }
        kstring::memcpy(tmp.as_mut_ptr(), path, n + 1);
        for i in 1..=n {
            if tmp[i] == b'/' || tmp[i] == 0 {
                let c = tmp[i];
                tmp[i] = 0;
                ext2::vfs_mkdir(tmp.as_ptr());
                tmp[i] = c;
            }
        }
        0
    }
}

fn write_file(path: *const u8, data: *const u8, len: usize) -> i32 {
    serial::swrite(b"[KLOG] EXT: write \0".as_ptr());
    serial::swrite(path);
    serial::swrite(b"\n\0".as_ptr());
    let mut parent = [0u8; 128];
    kstring::strncpy(parent.as_mut_ptr(), path, 127);
    parent[127] = 0;
    let mut i = kstring::strlen(parent.as_ptr()) as i32 - 1;
    while i > 0 {
        if parent[i as usize] == b'/' {
            parent[i as usize] = 0;
            mkdir_p(parent.as_ptr());
            break;
        }
        i -= 1;
    }
    let wr = ext2::vfs_write(path, data, len);
    serial::swrite(b"[KLOG] EXT: done \0".as_ptr());
    serial::swrite(path);
    serial::swrite(b"\n\0".as_ptr());
    wr
}

fn tar_oct(s: *const u8, n: usize) -> u32 {
    let mut v = 0u32;
    for i in 0..n {
        let c = unsafe { s.add(i).read() };
        if c == 0 {
            break;
        }
        if !(b'0'..=b'7').contains(&c) {
            continue;
        }
        v = (v << 3) + (c - b'0') as u32;
    }
    v
}

fn txpk_install_dir(id: *const u8, out: *mut u8, cap: usize) {
    kstring::strncpy(out, b"/aplicativos/\0".as_ptr(), cap - 1);
    unsafe {
        *out.add(cap - 1) = 0;
        let cur = kstring::strlen(out);
        kstring::strncat(out, id, cap - cur - 1);
    }
}

fn tar_name(hdr: *const u8) -> [u8; 101] {
    let mut name = [0u8; 101];
    kstring::memcpy(name.as_mut_ptr(), hdr, 100);
    name[100] = 0;
    let mut i = 99i32;
    while i >= 0 && (name[i as usize] == 0 || name[i as usize] == b' ') {
        name[i as usize] = 0;
        i -= 1;
    }
    name
}

fn txpk_read_manifest(pkg_path: *const u8, id: *const u8, out: *mut AppInfo) -> i32 {
    unsafe {
        let mut st = ext2::VfsStat {
            inode: 0,
            typ: 0,
            size: 0,
        };
        if ext2::vfs_stat(pkg_path, &mut st) != 0 || st.size == 0 {
            return -1;
        }
        let mut outdir = [0u8; 128];
        txpk_install_dir(id, outdir.as_mut_ptr(), outdir.len());
        let mut hdr = [0u8; 512];
        let mut off = 0usize;
        let fsz_total = st.size as usize;
        while off + 512 <= fsz_total {
            let rd = ext2::vfs_read_at(pkg_path, hdr.as_mut_ptr(), 512, off);
            if rd < 512 {
                break;
            }
            let mut empty = true;
            for i in 0..512 {
                if hdr[i] != 0 {
                    empty = false;
                    break;
                }
            }
            if empty {
                break;
            }
            let name = tar_name(hdr.as_ptr());
            let fsz = tar_oct(hdr.as_ptr().add(124), 12);
            let mut typ = hdr[156] as char;
            if typ == '\0' {
                typ = '0';
            }
            let data_off = off + 512;
            let next = off + 512 + ((fsz as usize + 511) & !511);
            let mut nm = name.as_ptr();
            if *nm == b'.' && *nm.add(1) == b'/' {
                nm = nm.add(2);
            }
            if typ == '0'
                && (kstring::strcmp(nm, b"manifest.txpk\0".as_ptr()) == 0
                    || kstring::strcmp(nm, b"app.cfg\0".as_ptr()) == 0)
                && fsz > 0
                && fsz < 4096
            {
                let mut mbuf = [0u8; 512];
                let ml = core::cmp::min(fsz as usize, mbuf.len() - 1);
                let mr = ext2::vfs_read_at(pkg_path, mbuf.as_mut_ptr(), ml, data_off);
                if mr > 0 {
                    mbuf[mr as usize] = 0;
                    let mut tmp = AppInfo::ZERO;
                    if parse_kv_buf(mbuf.as_ptr(), mr as usize, &mut tmp) == 0 {
                        kstring::strncpy((*out).name.as_mut_ptr(), tmp.name.as_ptr(), (*out).name.len() - 1);
                        kstring::strncpy((*out).version.as_mut_ptr(), tmp.version.as_ptr(), (*out).version.len() - 1);
                        kstring::strncpy((*out).author.as_mut_ptr(), tmp.author.as_ptr(), (*out).author.len() - 1);
                        kstring::strncpy((*out).description.as_mut_ptr(), tmp.description.as_ptr(), (*out).description.len() - 1);
                        kstring::strncpy((*out).deps.as_mut_ptr(), tmp.deps.as_ptr(), (*out).deps.len() - 1);
                        if tmp.icon[0] == b'/' {
                            kstring::strncpy((*out).icon.as_mut_ptr(), tmp.icon.as_ptr(), (*out).icon.len() - 1);
                        } else if tmp.icon[0] != 0 {
                            kstring::strncpy((*out).icon.as_mut_ptr(), outdir.as_ptr(), (*out).icon.len() - 1);
                            let cur = kstring::strlen((*out).icon.as_ptr());
                            kstring::strncat((*out).icon.as_mut_ptr(), b"/\0".as_ptr(), (*out).icon.len() - cur - 1);
                            let cur = kstring::strlen((*out).icon.as_ptr());
                            kstring::strncat((*out).icon.as_mut_ptr(), tmp.icon.as_ptr(), (*out).icon.len() - cur - 1);
                        }
                        if tmp.exec[0] == b'/' {
                            kstring::strncpy((*out).exec.as_mut_ptr(), tmp.exec.as_ptr(), (*out).exec.len() - 1);
                        } else if tmp.exec[0] != 0 {
                            kstring::strncpy((*out).exec.as_mut_ptr(), outdir.as_ptr(), (*out).exec.len() - 1);
                            let cur = kstring::strlen((*out).exec.as_ptr());
                            kstring::strncat((*out).exec.as_mut_ptr(), b"/\0".as_ptr(), (*out).exec.len() - cur - 1);
                            let cur = kstring::strlen((*out).exec.as_ptr());
                            kstring::strncat((*out).exec.as_mut_ptr(), tmp.exec.as_ptr(), (*out).exec.len() - cur - 1);
                        }
                        (*out).present = 1;
                        return 0;
                    }
                }
            }
            if next <= off {
                break;
            }
            off = next;
        }
        -1
    }
}

fn txpk_extract(pkg_path: *const u8, id: *const u8) -> i32 {
    unsafe {
        let mut st = ext2::VfsStat {
            inode: 0,
            typ: 0,
            size: 0,
        };
        if ext2::vfs_stat(pkg_path, &mut st) != 0 || st.size == 0 {
            return -1;
        }
        let buf = heap::kmalloc(st.size as usize);
        if buf.is_null() {
            return -1;
        }
        let r = ext2::vfs_read(pkg_path, buf, st.size as usize);
        if r <= 0 {
            heap::kfree(buf);
            return -1;
        }
        let len = r as usize;
        let mut outdir = [0u8; 128];
        txpk_install_dir(id, outdir.as_mut_ptr(), outdir.len());
        mkdir_p(b"/aplicativos\0".as_ptr());
        mkdir_p(outdir.as_ptr());
        let mut off = 0usize;
        while off + 512 <= len {
            let h = buf.add(off);
            let mut empty = true;
            for i in 0..512 {
                if h.add(i).read() != 0 {
                    empty = false;
                    break;
                }
            }
            if empty {
                break;
            }
            let name = tar_name(h);
            let fsz = tar_oct(h.add(124), 12);
            let mut typ = h.add(156).read() as char;
            if typ == '\0' {
                typ = '0';
            }
            let data_off = off + 512;
            let next = off + 512 + ((fsz as usize + 511) & !511);
            let mut nm = name.as_ptr();
            if *nm == b'.' && *nm.add(1) == b'/' {
                nm = nm.add(2);
            }
            let mut bad = *nm == b'/' || *nm == 0;
            let mut q = nm;
            while *q != 0 && !bad {
                if *q == b'.' && *q.add(1) == b'.' {
                    bad = true;
                }
                q = q.add(1);
            }
            if !bad && (typ == '5' || (fsz == 0 && ends_with(nm, b"/\0".as_ptr()))) {
                let mut dpath = [0u8; 160];
                kstring::strcpy(dpath.as_mut_ptr(), outdir.as_ptr());
                kstring::strcat(dpath.as_mut_ptr(), b"/\0".as_ptr());
                let cur = kstring::strlen(dpath.as_ptr());
                kstring::strncat(dpath.as_mut_ptr(), nm, 80);
                let _ = cur;
                mkdir_p(dpath.as_ptr());
            } else if !bad && typ == '0' {
                let mut fpath = [0u8; 160];
                kstring::strcpy(fpath.as_mut_ptr(), outdir.as_ptr());
                kstring::strcat(fpath.as_mut_ptr(), b"/\0".as_ptr());
                kstring::strncat(fpath.as_mut_ptr(), nm, 80);
                if data_off + fsz as usize <= len {
                    write_file(fpath.as_ptr(), buf.add(data_off), fsz as usize);
                }
            }
            if next <= off {
                break;
            }
            off = next;
        }
        heap::kfree(buf);
        let mut mpath = [0u8; 160];
        kstring::strncpy(mpath.as_mut_ptr(), outdir.as_ptr(), mpath.len() - 1);
        mpath[mpath.len() - 1] = 0;
        let cur = kstring::strlen(mpath.as_ptr());
        kstring::strncat(mpath.as_mut_ptr(), b"/.txpk-installed\0".as_ptr(), mpath.len() - cur - 1);
        write_file(mpath.as_ptr(), b"1".as_ptr(), 1);
        0
    }
}

fn dep_is_known(d: *const u8) -> bool {
    kstring::strcmp(d, b"libc\0".as_ptr()) == 0
        || kstring::strcmp(d, b"libbasicgfx\0".as_ptr()) == 0
        || kstring::strcmp(d, b"libtrixie\0".as_ptr()) == 0
        || kstring::strcmp(d, b"libm\0".as_ptr()) == 0
}

fn dep_is_satisfied(d: *const u8) -> bool {
    unsafe {
        if dep_is_known(d) {
            return true;
        }
        let mut p = [0u8; 160];
        let mut st = ext2::VfsStat {
            inode: 0,
            typ: 0,
            size: 0,
        };
        kstring::strncpy(p.as_mut_ptr(), b"/aplicativos/\0".as_ptr(), p.len() - 1);
        p[p.len() - 1] = 0;
        let cur = kstring::strlen(p.as_ptr());
        kstring::strncat(p.as_mut_ptr(), d, p.len() - cur - 1);
        let cur = kstring::strlen(p.as_ptr());
        kstring::strncat(p.as_mut_ptr(), b"/manifest.txpk\0".as_ptr(), p.len() - cur - 1);
        if ext2::vfs_stat(p.as_ptr(), &mut st) == 0 {
            return true;
        }
        kstring::strncpy(p.as_mut_ptr(), b"/aplicativos/\0".as_ptr(), p.len() - 1);
        p[p.len() - 1] = 0;
        let cur = kstring::strlen(p.as_ptr());
        kstring::strncat(p.as_mut_ptr(), d, p.len() - cur - 1);
        let cur = kstring::strlen(p.as_ptr());
        kstring::strncat(p.as_mut_ptr(), b".txpk\0".as_ptr(), p.len() - cur - 1);
        ext2::vfs_stat(p.as_ptr(), &mut st) == 0
    }
}

fn check_system_deps(a: *const AppInfo) -> i32 {
    unsafe {
        if (*a).deps[0] == 0 {
            return 0;
        }
        let mut buf = [0u8; 64];
        kstring::strncpy(buf.as_mut_ptr(), (*a).deps.as_ptr(), buf.len() - 1);
        buf[buf.len() - 1] = 0;
        for i in 0..64 {
            if buf[i] == b',' {
                buf[i] = b' ';
            }
            if buf[i] == 0 {
                break;
            }
        }
        let mut p = buf.as_mut_ptr();
        while *p != 0 {
            while *p == b' ' || *p == b'\t' {
                p = p.add(1);
            }
            if *p == 0 {
                break;
            }
            let mut tok = [0u8; 32];
            let mut t = 0usize;
            while *p != 0 && *p != b' ' && *p != b'\t' && t < 31 {
                tok[t] = *p;
                t += 1;
                p = p.add(1);
            }
            tok[t] = 0;
            if tok[0] != 0 && !dep_is_satisfied(tok.as_ptr()) {
                serial::swrite(b"[KLOG] APP: dependencia ausente: \0".as_ptr());
                serial::swrite(tok.as_ptr());
                serial::swrite(b"\\n\0".as_ptr());
                return -1;
            }
        }
        0
    }
}

/// Instala um pacote .txpk sob demanda (ver app.c original).
#[no_mangle]
pub extern "C" fn app_install_pkg(pkg_path: *const u8) -> i32 {
    if pkg_path.is_null() || unsafe { pkg_path.read() } == 0 {
        return -1;
    }
    unsafe {
        let mut bn = pkg_path;
        let mut q = pkg_path;
        while *q != 0 {
            if *q == b'/' {
                bn = q.add(1);
            }
            q = q.add(1);
        }
        let mut id = [0u8; 64];
        let mut ii = 0usize;
        while ii < 63 && *bn.add(ii) != 0 && *bn.add(ii) != b'.' {
            id[ii] = *bn.add(ii);
            ii += 1;
        }
        id[ii] = 0;
        if id[0] == 0 {
            return -1;
        }
        let mut tmp = AppInfo::ZERO;
        if txpk_read_manifest(pkg_path, id.as_ptr(), &mut tmp) != 0 {
            return -2;
        }
        if check_system_deps(&tmp) != 0 {
            return -3;
        }
        if txpk_extract(pkg_path, id.as_ptr()) != 0 {
            return -4;
        }
        serial::swrite(b"[KLOG] APP: instalado \0".as_ptr());
        serial::swrite(id.as_ptr());
        serial::swrite(b"\n\0".as_ptr());
        0
    }
}
