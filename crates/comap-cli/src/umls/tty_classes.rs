use std::{collections::HashMap, io::Cursor};

pub fn read_tty_classes() -> anyhow::Result<HashMap<String, String>> {
    let csv = Cursor::new(include_str!("tty_classes.csv"));
    let mut csv = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(csv);
    csv.records()
        .map(|r| -> anyhow::Result<_> {
            let r = r?;
            let [tty, tty_class]: [&str; 2] = r
                .into_iter()
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| anyhow::anyhow!("invalid row"))?;
            Ok((tty.to_owned(), tty_class.to_owned()))
        })
        .collect()
}
