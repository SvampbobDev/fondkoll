//! A small streaming XML walker on top of quick-xml that reports element
//! paths and leaf text. Enough for flat-ish regulatory files.

use std::io::BufRead;
use std::ops::ControlFlow;

use quick_xml::events::Event;
use quick_xml::reader::Reader;

use crate::error::{DataError, Result};

/// An event from [`walk`]. Paths are local element names from the root.
#[derive(Debug, PartialEq)]
pub enum XmlEvent<'a> {
    /// An element was opened.
    Open(&'a [String]),
    /// An attribute of the element just opened (unescaped value).
    Attr(&'a [String], &'a str, &'a str),
    /// An element without child elements was closed. Text is trimmed and
    /// entity references are resolved; empty for `<x/>` or `<x></x>`.
    Leaf(&'a [String], &'a str),
    /// An element with child elements was closed.
    Close(&'a [String]),
}

fn attrs<F>(e: &quick_xml::events::BytesStart<'_>, path: &[String], on_event: &mut F) -> ControlFlow<()>
where
    F: FnMut(XmlEvent<'_>) -> ControlFlow<()>,
{
    for a in e.attributes().flatten() {
        if a.key.as_namespace_binding().is_some() {
            continue;
        }
        let local = a.key.local_name();
        let key: &str = local.as_ref();
        let value = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|v| v.into_owned())
            .unwrap_or_default();
        on_event(XmlEvent::Attr(path, key, &value))?;
    }
    ControlFlow::Continue(())
}

/// Walk an XML document, calling `on_event` for each element. Return
/// `ControlFlow::Break(())` from the callback to stop early.
pub fn walk<R, F>(input: R, mut on_event: F) -> Result<()>
where
    R: BufRead,
    F: FnMut(XmlEvent<'_>) -> ControlFlow<()>,
{
    let mut reader = Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut path: Vec<String> = Vec::new();
    // Per open element: did it have child elements?
    let mut has_child: Vec<bool> = Vec::new();
    let mut text = String::new();

    loop {
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| DataError::Xml(format!("at byte {}: {e}", reader.error_position())))?;
        let flow = match event {
            Event::Start(e) => {
                if let Some(last) = has_child.last_mut() {
                    *last = true;
                }
                path.push(e.local_name().as_ref().to_owned());
                has_child.push(false);
                text.clear();
                let open = on_event(XmlEvent::Open(&path));
                if open.is_break() {
                    open
                } else {
                    attrs(&e, &path, &mut on_event)
                }
            }
            Event::Empty(e) => {
                if let Some(last) = has_child.last_mut() {
                    *last = true;
                }
                path.push(e.local_name().as_ref().to_owned());
                let mut a = on_event(XmlEvent::Open(&path));
                if a.is_continue() {
                    a = attrs(&e, &path, &mut on_event);
                }
                let b = if a.is_break() {
                    a
                } else {
                    on_event(XmlEvent::Leaf(&path, ""))
                };
                path.pop();
                if a.is_break() { a } else { b }
            }
            Event::Text(t) => {
                text.push_str(&t.into_inner());
                ControlFlow::Continue(())
            }
            Event::CData(t) => {
                text.push_str(&t.into_inner());
                ControlFlow::Continue(())
            }
            Event::GeneralRef(r) => {
                match r.resolve_char_ref() {
                    Ok(Some(c)) => text.push(c),
                    _ => match r.as_ref() {
                        "amp" => text.push('&'),
                        "lt" => text.push('<'),
                        "gt" => text.push('>'),
                        "quot" => text.push('"'),
                        "apos" => text.push('\''),
                        other => {
                            text.push('&');
                            text.push_str(other);
                            text.push(';');
                        }
                    },
                }
                ControlFlow::Continue(())
            }
            Event::End(_) => {
                let flow = if has_child.pop().unwrap_or(false) {
                    on_event(XmlEvent::Close(&path))
                } else {
                    on_event(XmlEvent::Leaf(&path, text.trim()))
                };
                path.pop();
                text.clear();
                flow
            }
            Event::Eof => break,
            _ => ControlFlow::Continue(()),
        };
        if flow.is_break() {
            break;
        }
        buf.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_paths_leaves_and_entities() {
        let xml = r#"<?xml version="1.0"?>
            <Root xmlns="urn:x"><A>  M&amp;G &#x41;B </A><B v="x&amp;y"/><C><D>1</D></C></Root>"#;
        let mut log = Vec::new();
        walk(xml.as_bytes(), |e| {
            log.push(match e {
                XmlEvent::Open(p) => format!("open {}", p.join("/")),
                XmlEvent::Leaf(p, t) => format!("leaf {}={t}", p.join("/")),
                XmlEvent::Close(p) => format!("close {}", p.join("/")),
                XmlEvent::Attr(p, k, v) => format!("attr {}@{k}={v}", p.join("/")),
            });
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(
            log,
            vec![
                "open Root",
                "open Root/A",
                "leaf Root/A=M&G AB",
                "open Root/B",
                "attr Root/B@v=x&y",
                "leaf Root/B=",
                "open Root/C",
                "open Root/C/D",
                "leaf Root/C/D=1",
                "close Root/C",
                "close Root",
            ]
        );
    }

    #[test]
    fn stops_early() {
        let xml = "<R><A>1</A><B>2</B></R>";
        let mut leaves = 0;
        walk(xml.as_bytes(), |e| {
            if let XmlEvent::Leaf(..) = e {
                leaves += 1;
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(leaves, 1);
    }

    #[test]
    fn malformed_input_is_an_error() {
        assert!(walk("<R><A></R>".as_bytes(), |_| ControlFlow::Continue(())).is_err());
    }
}
