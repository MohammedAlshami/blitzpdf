//! Development tool: prints what `blitzpdf::layout` finds.
//! layout FILE [chars|shapes|pictures|links|outline|roles|sum|bench]
use blitzpdf::layout::{layout, Gap};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = a.first() else {
        eprintln!("usage: layout FILE.pdf [chars|shapes|pictures|links|outline|roles|sum|bench]");
        std::process::exit(2);
    };
    let data = std::fs::read(path).expect("read");
    let what = a.get(1).map_or("sum", |s| s);
    if what == "bench" {
        for threads in [1, 0] {
            let mut t: Vec<f64> = (0..15)
                .map(|_| {
                    let s = std::time::Instant::now();
                    std::hint::black_box(layout(&data, threads).ok());
                    s.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            t.sort_by(f64::total_cmp);
            println!("threads {threads}: best {:.2} ms, median {:.2} ms", t[0], t[7]);
        }
        return;
    }
    let l = match layout(&data, 0) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
    };
    use std::io::Write;
    let mut o = std::io::BufWriter::new(std::io::stdout());
    let _ = match what {
        "outline" => l.outline.iter().try_for_each(|h| writeln!(o, "{}{}\t{:?}", "  ".repeat(h.level), h.title, h.target)),
        "tables" => blitzpdf::table::all(&l.pages).iter().enumerate().try_for_each(|(n, p)| {
            p.iter().try_for_each(|t| {
                writeln!(o, "## page {} {} rows {} cols {} header {}\t{}", n + 1, t.label, t.rows, t.cols, t.header, t.caption)?;
                t.grid().iter().try_for_each(|r| writeln!(o, "{}", r.join("\t")))
            })
        }),
        // Writes every picture to the folder given last.
        "images" => {
            let dir = std::path::Path::new(a.get(2).map_or(".", |s| s));
            std::fs::create_dir_all(dir).expect("folder");
            let doc = blitzpdf::Doc::open(&data).expect("open");
            let mut seen = std::collections::HashSet::new();
            l.pages.iter().enumerate().try_for_each(|(n, p)| {
                p.pictures.iter().filter(|x| x.object != 0).try_for_each(|x| {
                    if !seen.insert(x.object) {
                        return Ok(());
                    }
                    let name = format!("p{}-{}", n + 1, x.object);
                    match blitzpdf::image::image(&doc, x.object) {
                        Some(i) => {
                            std::fs::write(dir.join(format!("{name}.{}", i.ext)), &i.data)?;
                            writeln!(o, "{name}.{}\t{}x{}\t{} bytes", i.ext, i.width, i.height, i.data.len())
                        }
                        None => writeln!(o, "{name}\tnot readable"),
                    }
                })
            })
        }
        "guessed" => {
            let mut n = std::collections::BTreeMap::new();
            l.pages.iter().flat_map(|p| &p.chars).filter(|c| c.guessed).for_each(|c| *n.entry((c.font, c.code, c.ch)).or_insert(0) += 1);
            n.iter().try_for_each(|(k, n)| writeln!(o, "{}\t{:x}\t{}\t{n}", l.fonts[k.0 as usize].name, k.1, k.2))
        }
        // Every glyph shown, drawn as text. For checking `outline`.
        "glyphs" => {
            use blitzpdf::outline::{picture, Program, SIDE};
            let doc = blitzpdf::Doc::open(&data).expect("open");
            let mut seen = std::collections::BTreeMap::new();
            for c in l.pages.iter().flat_map(|p| &p.chars) {
                let e = seen.entry((c.font, c.code)).or_insert((c.ch, (c.x1 - c.x0) / c.size.max(0.01), 0));
                e.2 += 1;
            }
            let mut fonts = std::collections::HashMap::new();
            seen.iter().try_for_each(|(&(f, code), &(ch, w, n))| {
                let i = &l.fonts[f as usize];
                let p = fonts.entry(f).or_insert_with(|| if i.object == 0 { None } else { Program::load(&doc, doc.obj(i.object)) });
                let state = match p.as_ref().map(|p| p.glyph(code)) {
                    None => "no program",
                    Some(None) => "no glyph",
                    Some(Some(g)) if g.is_empty() => "blank",
                    Some(Some(g)) => {
                        let px = picture(&g, w).unwrap_or_default();
                        if a.get(2).is_some_and(|x| x == "draw") && !px.is_empty() {
                            for r in px[..SIDE * SIDE].chunks(SIDE) {
                                writeln!(o_err(), "{}", r.iter().map(|&v| if v > 0.6 { '#' } else if v > 0.25 { '+' } else { '.' }).collect::<String>())?;
                            }
                        }
                        if a.get(2).is_some_and(|x| x == "raw") {
                            let mut v: Vec<String> = px.iter().take(SIDE * SIDE).map(|v| format!("{:02x}", (v * 255.0) as u8)).collect();
                            v.extend(px.iter().skip(SIDE * SIDE).map(|v| format!(" {v:.4}")));
                            return writeln!(o, "{ch}\t{code:x}\t{n}\t{}\t{}", i.name, v.concat());
                        }
                        "drawn"
                    }
                };
                writeln!(o, "{state}\t{ch}\t{code:x}\t{n}\t{}", i.name)
            })
        }
        "roles" => {
            let mut v: Vec<_> = l.roles.iter().collect();
            v.sort();
            v.iter().try_for_each(|r| writeln!(o, "{r:?}"))
        }
        _ => l.pages.iter().enumerate().try_for_each(|(n, p)| match what {
            "chars" => p.chars.iter().try_for_each(|c| {
                let g = match c.gap {
                    Gap::None => '.',
                    Gap::Space if c.drawn => '_',
                    Gap::Space => '~',
                    Gap::Jump => '|',
                };
                writeln!(o, "{n}\t{}\t{:x}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{}\t{g}\t{}\t{}\t{:06x}\t{}\t{}", c.ch, c.code, c.x0, c.x1, c.y, c.size, c.angle, c.fake_bold as u8, c.hidden as u8, c.color, c.mcid, l.fonts[c.font as usize].name)
            }),
            "shapes" => p.shapes.iter().try_for_each(|s| writeln!(o, "{n}\t{s:?}")),
            "pictures" => p.pictures.iter().try_for_each(|s| writeln!(o, "{n}\t{s:?}")),
            "links" => p.links.iter().try_for_each(|s| writeln!(o, "{n}\t{s:?}")),
            _ => writeln!(o, "page {n}: {}x{} chars {} shapes {} pictures {} links {}", p.width, p.height, p.chars.len(), p.shapes.len(), p.pictures.len(), p.links.len()),
        }),
    };
}

fn o_err() -> std::io::Stderr {
    std::io::stderr()
}
