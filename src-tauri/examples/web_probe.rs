//! What the app gets to see of a web page, or of a search.
//!
//!   cargo run --example web_probe -- ADDRESS...
//!   cargo run --example web_probe -- --search WORDS

use proactive_agent_lib::config::InternetConfig;
use proactive_agent_lib::web::{address, Internet, Web};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let web = Internet::new();
    if args.first().is_some_and(|a| a == "--search") {
        let cfg = InternetConfig { search: true, ..Default::default() };
        match web.search(&args[1..].join(" "), None, &cfg).await {
            Ok(hits) => hits.iter().for_each(|h| println!("{}\n  {}\n  {}\n", h.title, h.url, h.snippet)),
            Err(e) => println!("failed: {e}"),
        }
        return;
    }
    for raw in args {
        println!("── {raw}");
        let Some(url) = address::parse(&raw) else {
            println!("not an address\n");
            continue;
        };
        match web.read(&url).await {
            Ok(p) => println!("{}\n{}{}\n{} characters\n\n{}\n", p.url, p.title, if p.partial { " (description only)" } else { "" }, p.text.chars().count(), p.text),
            Err(e) => println!("failed: {e}\n"),
        }
    }
}
