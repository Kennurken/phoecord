//! Small dex files for tests, here and in `phoecord-android-check`: nothing of Discord's is in this
//! repository. Built only for tests.

/// A class by its name with dots, and its methods: name and signature.
pub type Class<'a> = (&'a str, &'a [(&'a str, &'a str)]);

fn put(out: &mut [u8], at: usize, v: usize) {
    out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
}

fn push_uleb(out: &mut Vec<u8>, mut v: usize) {
    while v > 0x7f {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// The place of `item` in `all`, where it is put if it is not there.
fn number<T: PartialEq>(all: &mut Vec<T>, item: T) -> usize {
    all.iter().position(|i| *i == item).unwrap_or_else(|| {
        all.push(item);
        all.len() - 1
    })
}

/// The types of a signature, the result last.
fn types(signature: &str) -> Vec<String> {
    let mut types = Vec::new();
    let mut one = String::new();
    let mut long = false;
    for c in signature.chars().filter(|c| !"()".contains(*c)) {
        one.push(c);
        long = long || c == 'L';
        if c == ';' || (!long && c != '[') {
            types.push(std::mem::take(&mut one));
            long = false;
        }
    }
    types
}

/// The smallest file with what `dex.rs` reads: `strings`, one class with one method per entry of
/// `codes`, and `classes`, whose methods have no code.
pub fn dex(strings: &[&str], codes: &[&[u16]], classes: &[Class<'_>]) -> Vec<u8> {
    let mut strings: Vec<String> = strings.iter().map(ToString::to_string).collect();
    let mut type_ids = Vec::new();
    let mut protos = Vec::new();
    let mut methods = Vec::new();
    let mut defined = Vec::new();
    for (class, its) in classes {
        let descriptor = format!("L{};", class.replace('.', "/"));
        let string = number(&mut strings, descriptor);
        let class = number(&mut type_ids, string);
        let mut numbers = Vec::new();
        for (name, signature) in *its {
            let mut all: Vec<usize> = types(signature)
                .into_iter()
                .map(|t| {
                    let string = number(&mut strings, t);
                    number(&mut type_ids, string)
                })
                .collect();
            let result = all.pop().expect("a signature has a result");
            let proto = number(&mut protos, (result, all));
            let name = number(&mut strings, name.to_string());
            methods.push((class, proto, name));
            numbers.push(methods.len() - 1);
        }
        defined.push((class, numbers));
    }

    let ids = 0x70;
    let class = ids + 4 * strings.len();
    let mut out = vec![0; class + 32 * (1 + defined.len())];
    out[..8].copy_from_slice(b"dex\n039\0");
    put(&mut out, 0x38, strings.len());
    put(&mut out, 0x3c, ids);
    put(&mut out, 0x60, 1 + defined.len());
    put(&mut out, 0x64, class);
    for (i, s) in strings.iter().enumerate() {
        let at = out.len();
        put(&mut out, ids + 4 * i, at);
        push_uleb(&mut out, s.len());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }

    let mut offsets = Vec::new();
    for code in codes {
        offsets.push(out.len());
        out.extend_from_slice(&[0; 12]);
        out.extend_from_slice(&(code.len() as u32).to_le_bytes());
        out.extend(code.iter().flat_map(|u| u.to_le_bytes()));
    }
    let data = out.len();
    // No type has this number, so the class is nobody's.
    put(&mut out, class, u32::MAX as usize);
    put(&mut out, class + 24, data);
    // No static field, one of the instance, the methods.
    out.extend_from_slice(&[0, 1]);
    push_uleb(&mut out, codes.len());
    out.extend_from_slice(&[0, 5, 1]);
    for offset in offsets {
        out.extend_from_slice(&[1, 8]);
        push_uleb(&mut out, offset);
    }

    for (i, (of, numbers)) in defined.iter().enumerate() {
        let class = class + 32 * (i + 1);
        let data = out.len();
        put(&mut out, class, *of);
        put(&mut out, class + 24, data);
        // No field; the first method direct, the rest virtual: their numbers start anew.
        let direct = numbers.len().min(1);
        out.extend_from_slice(&[0, 0, direct as u8]);
        push_uleb(&mut out, numbers.len() - direct);
        for list in [&numbers[..direct], &numbers[direct..]] {
            let mut before = 0;
            for &number in list {
                push_uleb(&mut out, number - before);
                out.extend_from_slice(&[1, 0]);
                before = number;
            }
        }
    }

    let lists: Vec<usize> = protos
        .iter()
        .map(|(_, parameters)| {
            if parameters.is_empty() {
                return 0;
            }
            let at = out.len();
            out.extend((parameters.len() as u32).to_le_bytes());
            out.extend(parameters.iter().flat_map(|t| (*t as u16).to_le_bytes()));
            at
        })
        .collect();
    let words = |words: &[usize]| -> Vec<u8> {
        let words = words.iter();
        words.flat_map(|w| (*w as u32).to_le_bytes()).collect()
    };
    let mut section = |header: usize, items: Vec<Vec<u8>>| {
        put(&mut out, header, items.len());
        let at = out.len();
        put(&mut out, header + 4, at);
        out.extend(items.concat());
    };
    section(0x40, type_ids.iter().map(|t| words(&[*t])).collect());
    let protos = protos.iter().zip(lists);
    section(
        0x48,
        protos.map(|((r, _), list)| words(&[0, *r, list])).collect(),
    );
    let methods = methods.iter();
    section(
        0x58,
        methods
            .map(|(class, proto, name)| words(&[class | proto << 16, *name]))
            .collect(),
    );
    out
}
