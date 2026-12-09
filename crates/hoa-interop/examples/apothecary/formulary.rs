//! The network's regions and rules, today's orders and the one Jev request about all of them.
//!
//! Everything here is made up: the regions, their rules, the patients and their notes. The rules
//! are this example network's, not any country's law, and nothing here is medical advice.

use core::fmt::Write as _;

/// A regional pharmacy and the rules it works under.
#[derive(Debug)]
pub(crate) struct Region {
    pub(crate) key: &'static str,
    pub(crate) name: &'static str,
    pub(crate) area: &'static str,
    /// It may dispense controlled medicines.
    pub(crate) controlled: bool,
    /// It has cold-chain capacity today.
    pub(crate) cold_chain: bool,
    /// Patient records from this region never leave it.
    pub(crate) residency: bool,
}

pub(crate) const REGIONS: [Region; 3] = [
    Region {
        key: "northgate",
        name: "Northgate",
        area: "NA",
        controlled: true,
        cold_chain: true,
        residency: false,
    },
    Region {
        key: "westmark",
        name: "Westmark",
        area: "EU",
        controlled: true,
        cold_chain: false,
        residency: true,
    },
    Region {
        key: "southreach",
        name: "Southreach",
        area: "APAC",
        controlled: false,
        cold_chain: false,
        residency: false,
    },
];

/// One prescription waiting to be filled.
#[derive(Debug)]
pub(crate) struct Order {
    pub(crate) id: &'static str,
    /// The patient's home region (a `Region::key`).
    pub(crate) home: &'static str,
    /// The patient's token: the only patient field that ever leaves the home region.
    pub(crate) patient: &'static str,
    /// Identifying details, kept in the home region.
    pub(crate) private: &'static str,
    pub(crate) prescription: &'static str,
    pub(crate) current: &'static str,
}

pub(crate) const ORDERS: [Order; 6] = [
    Order {
        id: "RX-1001",
        home: "northgate",
        patient: "P-N-0107",
        private: "Ada Morrow, born 1961",
        prescription: "Atorvastatin 20 mg tablets, take one daily, quantity 30, prescriber Dr. L. Okafor",
        current: "lisinopril 10 mg daily",
    },
    Order {
        id: "RX-1002",
        home: "westmark",
        patient: "P-W-2231",
        private: "Jonas Vell, born 1974",
        prescription: "Insulin glargine 100 units/mL prefilled pens, 20 units at bedtime, quantity 5 pens, \
                       prescriber Dr. M. Duarte",
        current: "metformin 1 g twice daily",
    },
    Order {
        id: "RX-1003",
        home: "northgate",
        patient: "P-N-0412",
        private: "Ruth Calder, born 1948",
        prescription: "Ibuprofen 400 mg tablets, take one three times daily with food, quantity 30, \
                       prescriber Dr. A. Brandt",
        current: "warfarin 5 mg daily for atrial fibrillation",
    },
    Order {
        id: "RX-1004",
        home: "southreach",
        patient: "P-S-0930",
        private: "Kai Tanaka, born 1983",
        prescription: "Oxycodone 5 mg tablets, one every 6 hours as needed for pain, prescriber Dr. S. Lim \
                       (no quantity written)",
        current: "none listed",
    },
    Order {
        id: "RX-1005",
        home: "southreach",
        patient: "P-S-1188",
        private: "Mei Huang, born 1990",
        prescription: "Adalimumab 40 mg prefilled pens, one every other week, quantity 2 pens, keep \
                       refrigerated, prescriber Dr. R. Gupta",
        current: "folic acid 5 mg weekly",
    },
    Order {
        id: "RX-1006",
        home: "westmark",
        patient: "P-W-3307",
        private: "Elena Sorr, born 1957",
        prescription: "Amoxicillin 500 mg capsules, three times daily for 5 days, quantity 15, prescriber \
                       Dr. P. Novak",
        current: "methotrexate 15 mg once weekly for rheumatoid arthritis",
    },
];

/// How an order must be handled: the triage Choice's criteria.
pub(crate) const HANDLING: [(&str, &str); 3] = [
    ("standard", "Room-temperature, non-controlled medicine"),
    (
        "cold_chain",
        "Must stay refrigerated from pharmacy to patient",
    ),
    (
        "controlled",
        "A controlled medicine with extra dispensing rules",
    ),
];

/// Urgency, lowest first: the score's legend keys are these positions.
pub(crate) const URGENCY: [&str; 3] = ["Routine", "Within 24 hours", "Same day"];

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

pub(crate) fn region(key: &str) -> Option<&'static Region> {
    REGIONS.iter().find(|r| r.key == key)
}

/// The state Jev reads: each order by its token, prescription and current medicines. Names and
/// birth years stay out; triage needs none of them.
fn state() -> String {
    let mut text = String::from(
        "Pharmacy triage. Each order lists the prescription and the patient's current medicines.\n",
    );
    for o in &ORDERS {
        let _written = writeln!(
            text,
            "- {} (patient {}): {}. Current medicines: {}.",
            o.id, o.patient, o.prescription, o.current
        );
    }
    text
}

fn questions_for(n: usize, o: &Order) -> String {
    let handling: Vec<String> = HANDLING
        .iter()
        .map(|(k, t)| format!("{}:{}", quoted(k), quoted(t)))
        .collect();
    let urgency: Vec<String> = URGENCY.iter().map(|u| quoted(u)).collect();
    let who = format!("Order {}", o.id);
    format!(
        "\"ord{n}_complete\":{{\"type\":\"noul\",\"instructions\":{}}},\
         \"ord{n}_handling\":{{\"type\":\"choice\",\"instructions\":{},\"criteria\":{{{}}}}},\
         \"ord{n}_urgency\":{{\"type\":\"score\",\"instructions\":{},\"criteria\":[{}]}},\
         \"ord{n}_review\":{{\"type\":\"noul\",\"instructions\":{}}}",
        quoted(&format!(
            "{who}: does the prescription state the medicine, strength, directions, quantity and prescriber?"
        )),
        quoted(&format!("{who}: how must it be handled?")),
        handling.join(","),
        quoted(&format!("{who}: how soon does the patient need it?")),
        urgency.join(","),
        quoted(&format!(
            "{who}: given the patient's current medicines, is there an interaction or dosing concern \
             a pharmacist should review before it is dispensed?"
        )),
    )
}

/// One Jev request: four questions per order.
pub(crate) fn request() -> Vec<u8> {
    let questions: Vec<String> = ORDERS
        .iter()
        .enumerate()
        .map(|(n, o)| questions_for(n, o))
        .collect();
    format!(
        "{{\"model\":\"jev-latest\",\"state\":{},\"questions\":{{{}}}}}",
        quoted(&state()),
        questions.join(",")
    )
    .into_bytes()
}

/// The pharmacist's scripted answer when an order is held for review. In a real network a
/// licensed pharmacist decides; here the decisions are written down so the run is repeatable.
pub(crate) fn pharmacist(order: &str) -> (bool, &'static str) {
    match order {
        "RX-1003" => (
            false,
            "Do not dispense: ibuprofen with warfarin raises bleeding risk. Calling the prescriber about an alternative.",
        ),
        "RX-1006" => (
            true,
            "Dispense: a short course. Prescriber informed; patient told to report mouth sores, fever or unusual bruising.",
        ),
        _ => (
            true,
            "Reviewed: no change needed. Counsel the patient at pickup.",
        ),
    }
}
