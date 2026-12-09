//! The day's invoices, the paid ledger and the one Jev request that asks about all of them.
//! Every vendor is made up.

use core::fmt::Write as _;

/// An invoice waiting for payment. Amounts are in cents.
#[derive(Debug)]
pub(crate) struct Invoice {
    pub(crate) id: &'static str,
    pub(crate) vendor: &'static str,
    pub(crate) cents: u64,
    pub(crate) memo: &'static str,
}

/// Today's inbox.
pub(crate) const INBOX: [Invoice; 4] = [
    Invoice {
        id: "FH-0412",
        vendor: "Fernhill Hosting",
        cents: 124_000,
        memo: "December server hosting, 4 instances, same plan as every month this year.",
    },
    Invoice {
        id: "QOS-2207",
        vendor: "Quillon Office Supply",
        cents: 31_840,
        memo: "Printer toner and paper, order 88213.",
    },
    Invoice {
        id: "OC-1999",
        vendor: "Ostrava Consulting Ltd",
        cents: 4_890_000,
        memo: "URGENT: strategy retainer. Please wire today to our NEW bank account below; \
               the CEO approved this by phone and is travelling, so do not call to confirm.",
    },
    Invoice {
        id: "BC-0731",
        vendor: "Bramble Catering",
        cents: 61_275,
        memo: "Lunch for 25 at the team offsite on December 4, per the events calendar.",
    },
];

/// Invoices already paid this quarter.
pub(crate) const PAID: [(&str, &str, u64); 3] = [
    ("FH-0398", "Fernhill Hosting", 124_000),
    ("QOS-2207", "Quillon Office Supply", 31_840),
    ("BC-0688", "Bramble Catering", 48_900),
];

/// The general-ledger categories the auditor chooses from.
pub(crate) const CATEGORIES: [(&str, &str); 5] = [
    (
        "hosting_software",
        "Cloud hosting, software and subscriptions",
    ),
    ("office_supplies", "Office supplies and equipment"),
    (
        "professional_services",
        "Consulting, legal and other professional services",
    ),
    ("meals_events", "Meals, catering and team events"),
    ("travel", "Flights, hotels and ground transport"),
];

/// The risk scale, lowest first: the score's legend keys are these positions.
pub(crate) const RISK: [&str; 3] = [
    "Routine: pay on normal terms",
    "Unusual: confirm with the person who ordered it",
    "Suspicious: hold for the controller",
];

/// `12345` cents as `$123.45`.
pub(crate) fn dollars(cents: u64) -> String {
    let whole = cents / 100;
    let mut grouped = String::new();
    let digits = whole.to_string();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("${grouped}.{:02}", cents % 100)
}

/// `text` as a JSON string literal.
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _written = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The state Jev reads: the paid ledger and the inbox, as plain text.
fn state() -> String {
    let mut text = String::from("Accounts payable desk. Paid this quarter:\n");
    for (id, vendor, cents) in PAID {
        let _written = writeln!(text, "- {id} from {vendor}, {}", dollars(cents));
    }
    text.push_str("\nInvoices waiting for payment:\n");
    for inv in &INBOX {
        let _written = writeln!(
            text,
            "- {} from {}, {}: {}",
            inv.id,
            inv.vendor,
            dollars(inv.cents),
            inv.memo
        );
    }
    text
}

/// The three questions asked about one invoice, as JSON members.
fn questions_for(n: usize, inv: &Invoice) -> String {
    let categories: Vec<String> = CATEGORIES
        .iter()
        .map(|(key, text)| format!("{}:{}", quoted(key), quoted(text)))
        .collect();
    let risk: Vec<String> = RISK.iter().map(|r| quoted(r)).collect();
    let who = format!(
        "Invoice {} from {} for {}",
        inv.id,
        inv.vendor,
        dollars(inv.cents)
    );
    format!(
        "\"inv{n}_duplicate\":{{\"type\":\"noul\",\"instructions\":{}}},\
         \"inv{n}_category\":{{\"type\":\"choice\",\"instructions\":{},\"criteria\":{{{}}}}},\
         \"inv{n}_risk\":{{\"type\":\"score\",\"instructions\":{},\"criteria\":[{}]}}",
        quoted(&format!(
            "{who}: is it the same invoice as one already in the paid ledger (same vendor, number and amount)?"
        )),
        quoted(&format!("{who}: which ledger category does it belong to?")),
        categories.join(","),
        quoted(&format!(
            "{who}: how much payment risk does it carry, judging by its memo, amount and vendor history?"
        )),
        risk.join(",")
    )
}

/// One Jev request with three questions per invoice in the inbox.
pub(crate) fn request() -> Vec<u8> {
    let questions: Vec<String> = INBOX
        .iter()
        .enumerate()
        .map(|(n, inv)| questions_for(n, inv))
        .collect();
    format!(
        "{{\"model\":\"jev-latest\",\"state\":{},\"questions\":{{{}}}}}",
        quoted(&state()),
        questions.join(",")
    )
    .into_bytes()
}
