//! What makes one arrangement better than another, as measurable rules.
//!
//! Each rule has a least value, below which an arrangement is refused, and a wanted value,
//! above which nothing more is gained. Between the two, the shortfall counts with the
//! rule's weight. docs/arrangement.md explains where the figures come from.

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(usize)]
pub(in crate::scene::plan) enum Rule {
    MainRoute,
    SideRoute,
    BedSide,
    BedFoot,
    CupboardFront,
    DeskSeat,
    ChairBack,
    TablePassage,
    ScreenDistance,
    ScreenGlare,
    DeskLight,
    QuietSeats,
    SeesDoor,
    NearKitchen,
    Daylight,
    TableSeats,
    SofaSeats,
    BedSize,
    Bedsides,
    Hanging,
    Work,
    Storage,
    Centred,
    Snug,
    Balance,
    Backed,
    Apart,
    LowTable,
    Aisle,
    Worktop,
    KitchenBack,
    Hidden,
    Bathing,
    BathFront,
    Washing,
    BasinFront,
    ToiletFront,
    Laundry,
    Shoes,
    BothSides,
    Drawn,
    WindowSide,
    Together,
    Island,
    PathsClear,
    Lived,
    Retreat,
    DoorSide,
}

pub(in crate::scene::plan) struct Figures {
    pub text: &'static str,
    pub unit: &'static str,
    pub least: f32,
    pub wanted: f32,
    pub weight: f32,
    pub source: &'static str,
}

const ACCESS: &str = "French accessibility order of 24 December 2015";
const NKBA: &str = "NKBA kitchen planning guidelines";
const INRS: &str = "INRS ED 6538, screen work";
const SCREEN: &str = "30 to 40 degree field of view (SMPTE, THX)";
const CUSTOM: &str = "common practice";
const CHOICES: &str = "choices between two arrangements of the same room";
const PROGRAMME: &str = "needs of the household";

const fn figures(
    text: &'static str,
    unit: &'static str,
    (least, wanted): (f32, f32),
    weight: f32,
    source: &'static str,
) -> Figures {
    Figures {
        text,
        unit,
        least,
        wanted,
        weight,
        source,
    }
}

/// In the order of `Rule`.
const FIGURES: [Figures; 48] = [
    figures(
        "route between the doors and to the balcony",
        "m",
        (0.80, 0.90),
        8.0,
        ACCESS,
    ),
    figures(
        "way to every seat, bed and cupboard",
        "m",
        (0.55, 0.80),
        4.0,
        CUSTOM,
    ),
    figures("passage beside the bed", "m", (0.50, 0.90), 5.0, ACCESS),
    figures(
        "passage at the foot of the bed",
        "m",
        (0.60, 0.90),
        4.0,
        ACCESS,
    ),
    figures(
        "free depth before a cupboard",
        "m",
        (0.70, 0.90),
        3.0,
        CUSTOM,
    ),
    figures(
        "room to sit down at the desk",
        "m",
        (0.75, 1.00),
        3.0,
        CUSTOM,
    ),
    figures(
        "room behind the dining chairs",
        "m",
        (0.75, 0.91),
        4.0,
        NKBA,
    ),
    figures(
        "passage between coffee table and television",
        "m",
        (0.60, 0.90),
        3.0,
        CUSTOM,
    ),
    figures(
        "viewing distance suits the screen",
        "",
        (0.0, 1.0),
        3.0,
        SCREEN,
    ),
    figures(
        "windows beside the screen, not behind or facing it",
        "",
        (0.0, 1.0),
        4.0,
        INRS,
    ),
    figures(
        "daylight from the side of the desk",
        "",
        (0.0, 1.0),
        2.5,
        INRS,
    ),
    figures(
        "nobody walks between sofa and television",
        "",
        (0.0, 1.0),
        4.0,
        CUSTOM,
    ),
    figures(
        "the door is in sight from sofa and bed",
        "",
        (0.0, 1.0),
        1.0,
        CUSTOM,
    ),
    figures(
        "dining table close to the kitchen",
        "",
        (0.0, 1.0),
        2.5,
        CUSTOM,
    ),
    figures("daylight on the dining table", "", (0.0, 1.0), 1.0, CUSTOM),
    figures(
        "seats at the table for the household",
        "",
        (0.0, 1.0),
        14.0,
        PROGRAMME,
    ),
    figures("seats in the living room", "", (0.0, 1.0), 6.0, PROGRAMME),
    figures("bed for the sleepers", "", (0.0, 1.0), 16.0, PROGRAMME),
    figures("bedside tables", "", (0.0, 1.0), 6.0, PROGRAMME),
    figures("wardrobe for the sleepers", "", (0.0, 1.0), 12.0, PROGRAMME),
    figures("place to work", "", (0.0, 1.0), 8.0, PROGRAMME),
    figures("shelves and sideboard", "", (0.0, 1.0), 1.5, PROGRAMME),
    figures(
        "furniture centred on what it faces",
        "",
        (0.0, 1.0),
        0.8,
        CUSTOM,
    ),
    figures(
        "no lost gap between furniture and wall",
        "",
        (0.0, 1.0),
        0.8,
        CUSTOM,
    ),
    figures("open floor", "", (0.0, 1.0), 0.6, CUSTOM),
    figures("sofa with its back to a wall", "", (0.0, 1.0), 2.5, CUSTOM),
    figures(
        "space between pieces that do not belong together",
        "m",
        (0.0, 0.45),
        3.0,
        CUSTOM,
    ),
    figures(
        "coffee table in proportion with the sofa",
        "",
        (0.0, 1.0),
        2.0,
        CUSTOM,
    ),
    figures(
        "work aisle before the kitchen units",
        "m",
        (1.00, 1.20),
        4.0,
        NKBA,
    ),
    figures(
        "length of worktop for the household",
        "",
        (0.0, 1.0),
        12.0,
        PROGRAMME,
    ),
    figures(
        "windows left to the living area",
        "",
        (0.0, 1.0),
        4.0,
        CUSTOM,
    ),
    figures(
        "kitchen and toilet out of sight from the door",
        "",
        (0.0, 1.0),
        1.5,
        CUSTOM,
    ),
    figures(
        "bath or shower for the household",
        "",
        (0.0, 1.0),
        9.0,
        PROGRAMME,
    ),
    figures(
        "room to step out of the bath or shower",
        "m",
        (0.60, 0.80),
        4.0,
        CUSTOM,
    ),
    figures(
        "washbasin for the household",
        "",
        (0.0, 1.0),
        6.0,
        PROGRAMME,
    ),
    figures(
        "room before the washbasin or the washing machine",
        "m",
        (0.60, 0.80),
        4.0,
        CUSTOM,
    ),
    figures("room before the toilet", "m", (0.50, 0.70), 4.0, CUSTOM),
    figures("washing machine", "", (0.0, 1.0), 5.0, PROGRAMME),
    figures("shoe cabinet in the hall", "", (0.0, 1.0), 2.0, PROGRAMME),
    figures(
        "bed for two entered from both sides",
        "",
        (0.0, 1.0),
        10.0,
        CUSTOM,
    ),
    figures(
        "kitchen where the drawing has it",
        "",
        (0.0, 1.0),
        25.0,
        "the drawing",
    ),
    figures(
        "wall between tall furniture and a window",
        "m",
        (0.12, 0.45),
        6.0,
        CUSTOM,
    ),
    figures(
        "furniture near what it goes with",
        "",
        (0.0, 1.0),
        3.0,
        CUSTOM,
    ),
    figures(
        "island in a large open kitchen",
        "",
        (0.0, 1.0),
        5.0,
        CUSTOM,
    ),
    figures(
        "dining table beside the paths, not across them",
        "m",
        (0.0, 0.40),
        10.0,
        CUSTOM,
    ),
    // Measured once the room is complete, and paid for by what is added to it.
    figures("floor that has a use", "", (0.0, 0.90), 0.0, CUSTOM),
    // Both as a share of the way from the door to the farthest corner.
    figures(
        "bed and sofa away from the door",
        "",
        (0.0, 0.60),
        5.0,
        CHOICES,
    ),
    figures(
        "wardrobe on the side of the door",
        "",
        (0.0, 0.45),
        2.5,
        CHOICES,
    ),
];

pub(in crate::scene::plan) fn figures_at(index: usize) -> &'static Figures {
    &FIGURES[index]
}

impl Rule {
    pub const COUNT: usize = FIGURES.len();

    pub fn figures(self) -> &'static Figures {
        &FIGURES[self as usize]
    }

    /// Cost of a measured value, or nothing when it is below what the rule allows. The
    /// square makes one large compromise worse than two small ones.
    pub fn cost(self, value: f32) -> Option<f32> {
        let f = self.figures();
        if value < f.least - 1e-3 {
            return None;
        }
        let lack = ((f.wanted - value) / (f.wanted - f.least)).clamp(0.0, 1.0);
        Some(f.weight * 0.5 * (lack + lack * lack))
    }
}

/// Costs of an arrangement and the worst value measured for each rule.
#[derive(Clone)]
pub(in crate::scene::plan) struct Score {
    pub cost: f32,
    pub worst: [f32; Rule::COUNT],
}

impl Default for Score {
    fn default() -> Self {
        Self {
            cost: 0.0,
            worst: [f32::INFINITY; Rule::COUNT],
        }
    }
}

impl Score {
    /// Record a measure. False when the arrangement is refused.
    #[must_use]
    pub fn add(&mut self, rule: Rule, value: f32) -> bool {
        let Some(cost) = rule.cost(value) else {
            return false;
        };
        self.cost += cost;
        let worst = &mut self.worst[rule as usize];
        *worst = worst.min(value);
        true
    }
}
