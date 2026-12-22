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
