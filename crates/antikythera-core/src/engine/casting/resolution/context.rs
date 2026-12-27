//! `EffectCtx`: what a resolving spell or ability knows, and what one of its
//! instructions tells the next. Every effect handler that needs any of it
//! takes the one context, so a new piece of resolution state is a field
//! here and a default in `EffectCtx::new`: no signature and no other place
//! that builds a context changes.
//!
//! What belongs here is what an instruction is given (the source, the
//! controller, the targets, what set off the trigger, X) and what it leaves
//! for the instructions after it (`did`, `created`, `chosen`, ...). The
//! fields are ids and small values, never borrows of the state, since a
//! handler holds the state mutably. What only one effect reads is an
//! argument of its handler, and what outlasts the resolution is on the
//! state (`this_way`, `lki`).

use crate::ids::{ObjId, PlayerId};
use crate::state::{Chosen, Target};
use smallvec::SmallVec;

/// What a resolving spell or ability knows while its effects apply.
#[allow(clippy::struct_excessive_bools)] // independent facts
#[derive(Clone)]
pub(in crate::engine) struct EffectCtx {
    /// The spell, or the ability's source (by the id it had when it
    /// triggered).
    pub source: ObjId,
    pub controller: PlayerId,
    pub targets: Vec<Target>,
    /// Per target of a variable group: the damage or counters the caster
    /// divided onto it (CR 601.2d); empty if nothing is divided.
    pub division: Vec<u32>,
    /// Per target: still legal on resolution (CR 608.2b).
    pub legal: Vec<bool>,
    pub trigger_obj: Option<ObjId>,
    pub trigger_player: Option<PlayerId>,
    /// The triggering event's amount, for "that much".
    pub trigger_amount: u32,
    /// `StackAbility::trigger_other`: "that Aura" of an Aura-attached
    /// trigger.
    pub trigger_other: Option<ObjId>,
    /// The object the most recent effect of this resolution created or
    /// moved (a token, an exiled card), for "sacrifice it" clauses that
    /// follow (`Recipient::CreatedObject`).
    pub created: Option<ObjId>,
    /// The card the last "if it's a land card" of this resolution asked
    /// about (`Effect::IfCard`): a second one is about the same card, not
    /// a token the first created.
    pub asked_card: Option<ObjId>,
    /// The tokens the most recent token-creating effect of this resolution
    /// created ("those tokens", `Recipient::CreatedTokens`).
    pub created_tokens: SmallVec<[ObjId; 2]>,
    /// The tokens this resolution's earlier token-creating effects created:
    /// "create a Cat, a Bird, and an Ox. For each of those tokens, ..."
    /// (Liberated Livestock).
    pub earlier_tokens: SmallVec<[ObjId; 2]>,
    /// The cards the last "mill a card" milled, when a replacement effect
    /// made it more than one ("You may play that card this turn": any of
    /// them, Tablet of Discovery's ruling); `created` is the last of them.
    pub milled: SmallVec<[ObjId; 2]>,
    /// The cards revealed this way, in the order revealed, still in their
    /// library ("Put all cards revealed this way into your hand",
    /// `Effect::RevealUntil`).
    pub revealed: Vec<ObjId>,
    /// X of the resolving spell (CR 107.3); 0 for abilities.
    pub x: u32,
    /// Whether the last optional action ("you may pay {1}") happened, for
    /// "If you do"; true until one is declined, so "if you do" after a
    /// mandatory action ("Sacrifice this creature. If you do, ...")
    /// follows it.
    pub did: bool,
    /// What the controller chose as this resolution went ("Choose a
    /// creature type.", CR 608.2d), for the filters and effects that refer
    /// to it later in the resolution.
    pub chosen: Chosen,
    /// Players who couldn't do what the last per-player effect asked
    /// ("each opponent discards a card. For each opponent who can't, you
    /// draw a card"): those with too few cards in hand to discard.
    pub couldnt: u32,
    /// The definition whose counts `Num::Count` indexes when not the
    /// source's: an ability another card granted it (Galuf's Final Act's
    /// "equal to its power"), or a spliced card.
    pub counts: Option<crate::card::CardRef>,
    /// The card the source has the ability from, when it is none of its own
    /// (`GameState::lent`): "the exiled card" and "the chosen color" are
    /// that card's abilities' (CR 607.5).
    pub lent: Option<crate::card::CardRef>,
    /// The ability's source left its zone before the ability began to
    /// resolve, other than by a move the ability can follow
    /// (`GameState::moved_source_known`): "this" is a new object the
    /// ability can't find (CR 400.7), so `Recipient::Source` doesn't
    /// follow it (w28-rules-15).
    pub source_left: bool,
    /// The ability triggered as `trigger_obj` entered or on something it
    /// did or that happened to it (`TriggerSpec::object_stays`), and that
    /// permanent has left the battlefield since: the card it became is a
    /// new object "it" doesn't name (CR 400.7).
    pub object_left: bool,
    /// The ability triggered on `trigger_obj` being cast (or copied), and
    /// that spell has left the stack since: the card it became is a new
    /// object "it" doesn't name (CR 400.7).
    pub cast_left: bool,
    /// "You may pay {0} rather than pay the echo cost for permanents you
    /// control." (Thick-Skinned Goblin, CR 118.9): set as an echo
    /// trigger resolves for a controller with such a permanent, who may
    /// then pay nothing (`free_echo_effect`).
    pub echo_free: bool,
    /// What comes next is an echo cost, paid or not (CR 702.30a).
    pub echo: bool,
    /// Why `did` is false, for an "Otherwise" after a conditional.
    pub idle: Idle,
    /// A mill of more cards than the library held is what made `did`
    /// false: the next chosen act answers for itself.
    pub mill_short: bool,
    /// The effect just before had this player draw this many cards: "you
    /// draw X cards and lose X life" fixes X once (CR 608.2h), whatever
    /// the draws change (a dredge, a replacement that makes a token).
    pub drew: Option<(crate::ids::PlayerId, crate::card::Num, u32)>,
    /// The instruction just carried out was to draw cards, and fewer were
    /// drawn (none left, "can't draw", a draw replaced): "when you do"
    /// right after it doesn't trigger (The Royal Scions' ruling), though
    /// "if you do" holds (CR 118.12; The Celestus' ruling).
    pub drew_short: bool,
    /// The instruction just carried out was to put a counter on something,
    /// and this many were put (more than one under Doubling Season): "when
    /// you do" right after it triggers once for each (CR 603.12a; Etched
    /// Slith's ruling).
    pub each_put: u32,
}

/// Whether an instruction that could do nothing (a counter for a permanent
/// that has left) is what made `EffectCtx::did` false.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::engine) enum Idle {
    /// None did.
    No,
    /// One did.
    Action,
    /// One did inside the conditional just before, which held: "if you do"
    /// after it doesn't follow, and neither does "otherwise" (CR 608.2c).
    Branch,
}

impl EffectCtx {
    /// Target `n`, unless it was illegal as the spell or ability began to
    /// resolve: "If part of the effect requires information about an
    /// illegal target, it fails to determine any such information." (CR
    /// 608.2b). One this resolution has moved since is still known.
    pub fn known_target(&self, n: usize) -> Option<&Target> {
        self.targets
            .get(n)
            .filter(|_| self.legal.get(n) != Some(&false))
    }

    /// The context of an effect of `source` that `controller` controls,
    /// with no targets, nothing that set it off, X of 0, and nothing done
    /// yet. Set what differs with struct update syntax:
    /// `EffectCtx { x, ..EffectCtx::new(source, controller) }`.
    pub fn new(source: ObjId, controller: PlayerId) -> Self {
        Self {
            source,
            controller,
            targets: Vec::new(),
            division: Vec::new(),
            legal: Vec::new(),
            trigger_obj: None,
            trigger_player: None,
            trigger_amount: 0,
            trigger_other: None,
            created: None,
            asked_card: None,
            created_tokens: SmallVec::new(),
            earlier_tokens: SmallVec::new(),
            milled: SmallVec::new(),
            revealed: Vec::new(),
            x: 0,
            did: true,
            chosen: Chosen::None,
            couldnt: 0,
            counts: None,
            lent: None,
            source_left: false,
            object_left: false,
            cast_left: false,
            echo_free: false,
            echo: false,
            idle: Idle::No,
            mill_short: false,
            drew: None,
            drew_short: false,
            each_put: 0,
        }
    }

    /// The cards "that card" is after an instruction to mill one milled
    /// several (CR 701.17d), if nothing since has made it another; empty
    /// otherwise.
    pub fn milled_together(&self) -> &[ObjId] {
        if self.milled.len() > 1 && self.milled.last().copied() == self.created {
            &self.milled
        } else {
            &[]
        }
    }

    /// The instruction did nothing, so "if you do" doesn't follow (CR
    /// 608.2c).
    pub fn nothing_done(&mut self) {
        if self.did {
            self.did = false;
            self.idle = Idle::Action;
        }
    }
}
