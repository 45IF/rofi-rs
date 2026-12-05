use std::{
    io::{self, Read, Write},
    num::NonZeroUsize,
};

const INPUT_LIMIT: u64 = 16 * 1024 * 1024;
const ROW_LIMIT: usize = 100_000;

pub struct Options {
    pub prompt: String,
    pub lines: NonZeroUsize,
    pub filter: String,
    pub selected: usize,
    pub dump: bool,
    separator: char,
    format: String,
    insensitive: bool,
    no_custom: bool,
}

impl Options {
    pub fn parse(args: &[String]) -> io::Result<Self> {
        let mut options = Self {
            prompt: "dmenu".into(),
            lines: NonZeroUsize::new(15).unwrap(),
            filter: String::new(),
            selected: 0,
            dump: false,
            separator: '\n',
            format: "s".into(),
            insensitive: false,
            no_custom: false,
        };
        let mut args = args.iter();
        while let Some(flag) = args.next() {
            let mut value = || {
                args.next()
                    .ok_or_else(|| invalid(format!("missing value for {flag}")))
            };
            match flag.as_str() {
                "-dmenu" | "-sync" | "-no-config" => {}
                "-i" => options.insensitive = true,
                "-no-custom" => options.no_custom = true,
                "-dump" => options.dump = true,
                "-p" => options.prompt.clone_from(value()?),
                "-filter" => {
                    let filter = value()?;
                    if filter.len() > super::QUERY_BYTES || filter.chars().any(char::is_control) {
                        return Err(invalid(
                            "-filter requires single-line text up to 4000 bytes",
                        ));
                    }
                    options.filter.clone_from(filter);
                }
                "-selected-row" => options.selected = value()?.parse().map_err(invalid)?,
                "-l" | "-lines" => {
                    options.lines = value()?.parse().map_err(invalid)?;
                    if options.lines.get() > 30 {
                        return Err(invalid("-l requires 1–30 rows"));
                    }
                }
                "-format" => {
                    let format = value()?;
                    if format.contains('p') {
                        return Err(invalid(
                            "native dmenu does not support the markup-stripping format p",
                        ));
                    }
                    options.format.clone_from(format);
                }
                "-sep" => {
                    let separator = value()?;
                    let mut chars = separator.chars();
                    options.separator = chars
                        .next()
                        .filter(|_| chars.next().is_none())
                        .ok_or_else(|| invalid("-sep requires exactly one character"))?;
                }
                _ => return Err(invalid(format!("unsupported native dmenu option {flag}"))),
            }
        }
        Ok(options)
    }
}

pub struct Menu {
    pub options: Options,
    pub rows: Vec<String>,
    folded: Option<Vec<String>>,
}

impl Menu {
    pub fn read(options: Options, input: impl Read) -> io::Result<Self> {
        let mut raw = String::new();
        input.take(INPUT_LIMIT + 1).read_to_string(&mut raw)?;
        if raw.len() as u64 > INPUT_LIMIT {
            return Err(invalid("dmenu input exceeds 16 MiB"));
        }
        if raw.contains('\0') {
            return Err(invalid("native dmenu does not support Rofi row options"));
        }
        let rows: Vec<_> = raw
            .split_terminator(options.separator)
            .take(ROW_LIMIT + 1)
            .map(str::to_owned)
            .collect();
        if rows.len() > ROW_LIMIT {
            return Err(invalid("dmenu input exceeds 100,000 rows"));
        }
        let folded = options
            .insensitive
            .then(|| rows.iter().map(|row| row.to_lowercase()).collect());
        Ok(Self {
            options,
            rows,
            folded,
        })
    }

    pub fn rank(&self, query: &str) -> Vec<usize> {
        let folded_query;
        let (rows, query) = if let Some(rows) = &self.folded {
            folded_query = query.to_lowercase();
            (rows, folded_query.as_str())
        } else {
            (&self.rows, query)
        };
        let tokens: Vec<_> = query.split_whitespace().collect();
        rows.iter()
            .enumerate()
            .filter_map(|(i, row)| tokens.iter().all(|token| row.contains(token)).then_some(i))
            .collect()
    }

    // EOF has no selectable row in -no-custom mode.
    pub fn accepts(&self, row: Option<usize>) -> bool {
        row.is_some() || !self.options.no_custom
    }

    pub fn use_custom(&self, requested: bool) -> bool {
        requested && !self.options.no_custom
    }

    pub fn write(&self, mut out: impl Write, row: Option<usize>, query: &str) -> io::Result<()> {
        let text = row.map_or(query, |i| self.rows[i].as_str());
        for ch in self.options.format.chars() {
            match ch {
                's' => write!(out, "{text}")?,
                'i' => write!(out, "{}", row.map_or(-1, |i| i as isize))?,
                'd' => write!(out, "{}", row.map_or(0, |i| i + 1))?,
                'f' => write!(out, "{query}")?,
                'q' => write!(out, "{}", shell_quote(text))?,
                'F' => write!(out, "{}", shell_quote(query))?,
                _ => write!(out, "{ch}")?,
            }
        }
        writeln!(out)
    }
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn invalid(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(args: &[&str], input: &str) -> Menu {
        let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
        Menu::read(Options::parse(&args).unwrap(), input.as_bytes()).unwrap()
    }

    #[test]
    fn keeps_input_order_duplicates_and_indices_with_unicode_matching() {
        let menu = menu(
            &["-i", "-sep", "|", "-format", "i:d:s:f:q"],
            "Éditeur β|Other|ÉDITEUR β|",
        );
        assert_eq!(menu.rank("β   éd"), vec![0, 2]);
        let mut output = Vec::new();
        menu.write(&mut output, Some(2), "éd").unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "2:3:ÉDITEUR β:éd:'ÉDITEUR β'\n"
        );
    }

    #[test]
    fn custom_restriction_and_shell_quoting() {
        let menu = menu(&["-no-custom", "-format", "s"], "row\n\n");
        assert!(!menu.accepts(None));
        assert!(!menu.use_custom(true));
        assert!(menu.accepts(Some(0)));
        assert_eq!(menu.rows, ["row", ""]);
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
        let mut output = Vec::new();
        menu.write(&mut output, Some(1), "").unwrap();
        assert_eq!(output, b"\n");
    }

    #[test]
    fn rejects_unsupported_options_and_binary_row_metadata() {
        assert!(Options::parse(&["-markup-rows".into()]).is_err());
        assert!(Options::parse(&["-format".into(), "p".into()]).is_err());
        assert!(Options::parse(&["-filter".into(), "a\nb".into()]).is_err());
        assert!(Options::parse(&["-filter".into(), "a".repeat(4001)]).is_err());
        assert!(Options::parse(&["-p".into()]).is_err());
        assert!(Options::parse(&["-l".into(), "0".into()]).is_err());
        let options = Options::parse(&[]).unwrap();
        assert!(Menu::read(options, b"row\0icon\x1ftest".as_slice()).is_err());
    }
}
