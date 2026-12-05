use drun_rs::port::SearchIndex;
use std::{env, error::Error, fs, hint::black_box, time::Instant};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [catalog, queries, rounds] = args.as_slice() else {
        return Err("usage: catalog CATALOG.tsv QUERIES.txt ROUNDS".into());
    };
    let catalog = fs::read_to_string(catalog)?;
    let queries = fs::read_to_string(queries)?;
    let rounds: usize = rounds.parse()?;
    let rows: Vec<_> = catalog
        .lines()
        .map(|line| {
            line.split_once('\t')
                .ok_or("expected tab-separated catalog")
        })
        .collect::<Result<_, _>>()?;
    let index = SearchIndex::new(rows);
    let mut checksum = 0;
    let start = Instant::now();
    for _ in 0..rounds.max(1) {
        for query in queries.lines() {
            for row in index.rank(black_box(query)) {
                checksum += row;
                if rounds == 0 {
                    print!("{row} ");
                }
            }
            if rounds == 0 {
                println!();
            }
        }
    }
    if rounds > 0 {
        println!("{} {checksum}", start.elapsed().as_micros());
    }
    Ok(())
}
