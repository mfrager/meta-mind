//! Perf: a 500-test JUnit bundle parses and combines in seconds
//! (plan budget: verification of a 500-test suite < 60 s on fixture).

use std::time::{Duration, Instant};

use mm_primitive_verify::collectors::JunitCollector;

#[test]
fn five_hundred_case_suite_verifies_fast() {
    let mut xml = String::from(r#"<?xml version="1.0"?><testsuites>"#);
    for suite in 0..10 {
        xml.push_str(&format!(
            r#"<testsuite name="suite{suite}" tests="50" failures="0" errors="0" skipped="1">"#
        ));
        for case in 0..50 {
            xml.push_str(&format!(r#"<testcase name="t{case}" />"#));
        }
        xml.push_str("</testsuite>");
    }
    xml.push_str("</testsuites>");
    let started = Instant::now();
    let suites = JunitCollector::parse_suites(&xml).expect("parses");
    assert_eq!(suites.len(), 10);
    assert_eq!(suites.iter().map(|suite| suite.tests).sum::<u64>(), 500);
    assert!(suites
        .iter()
        .all(|suite| { suite.result() == mm_primitive_core::EvidenceResult::Pass }));
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "500-test suite well inside the 60 s budget"
    );
}
