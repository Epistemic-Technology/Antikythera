//! Mana added as an effect resolves (CR 106), and restrictions and riders
//! on how it may be spent.

use crate::card::{AbilityId, Effect, ManaRestriction, Num, ObjFilter, Who};
use crate::decision::{Choice, DecisionKind};
use crate::engine::casting::EffectCtx;
use crate::ids::ObjId;
use crate::mana::{Color, ColorSet, Mana};
use crate::state::{Chosen, GameState};
use smallvec::SmallVec;

impl GameState {
    /// `Effect::AddMana`.
    pub(in crate::engine::casting) fn add_mana_effect(
        &mut self,
        ctx: &mut EffectCtx,
        mana: &[crate::mana::Mana],
    ) {
        let p = ctx.controller;
        for m in mana {
            let m = match *m {
                Mana::Any => {
                    let options: Vec<Choice> = Color::ALL.into_iter().map(Choice::Color).collect();
                    let k = self.choose_mid(p, DecisionKind::ChooseColor, options);
                    let c = Color::ALL[k.min(4)];
                    // "This creature becomes that color": the color
                    // of the mana, for the rest of the resolution.
                    if matches!(ctx.chosen, Chosen::None) {
                        ctx.chosen = Chosen::Color(c);
                    }
                    Mana::Colored(c)
                }
                // Ruling: no chosen color, no mana.
                Mana::Chosen => match self.chosen_color_of(ctx) {
                    Some(c) => Mana::Colored(c),
                    None => continue,
                },
                m => m,
            };
            self.player_mut(p).mana_pool.add(m);
        }
        self.bump();
    }

    /// `Effect::AddManaOneOf`.
    pub(in crate::engine::casting) fn add_mana_one_of_effect(
        &mut self,
        ctx: &EffectCtx,
        mana: &[crate::mana::Mana],
    ) {
        let p = ctx.controller;
        let chosen = self.chosen_color_of(ctx);
        let options: Vec<Choice> = mana
            .iter()
            .filter_map(|m| match m {
                Mana::Colored(c) => Some(Choice::Color(*c)),
                Mana::Chosen => chosen.map(Choice::Color),
                _ => None,
            })
            .collect();
        let m = if options.len() == mana.len() && !options.is_empty() {
            let k = self.choose_mid(p, DecisionKind::ChooseColor, options.clone());
            match options[k.min(options.len() - 1)] {
                Choice::Color(c) => Mana::Colored(c),
                _ => unreachable!("color options"),
            }
        } else {
            mana.first().copied().unwrap_or(Mana::Colorless)
        };
        self.player_mut(p).mana_pool.add(m);
        self.bump();
    }

    /// `Effect::AddManaTimes`.
    pub(in crate::engine::casting) fn add_mana_times_effect(
        &mut self,
        ctx: &mut EffectCtx,
        mana: crate::mana::Mana,
        count: Num,
    ) {
        let p = ctx.controller;
        // "Choose a color. Add an amount of mana of that color equal
        // to your devotion to that color." (Nykthos): the color is
        // chosen before the amount is counted.
        let early = if mana == Mana::Any && self.is_devotion_chosen(count, ctx) {
            let options: Vec<Choice> = Color::ALL.into_iter().map(Choice::Color).collect();
            let k = self.choose_mid(p, DecisionKind::ChooseColor, options);
            let c = Color::ALL[k.min(4)];
            ctx.chosen = Chosen::Color(c);
            Some(c)
        } else {
            None
        };
        let n = self.eval_num(count, ctx);
        // "Choose a color. Target player adds three mana of the
        // chosen color ..." (Radiant Lotus): with no color the
        // source chose, the one this resolution chose (CR 608.2d:
        // the controller's, even when another player adds it).
        let chosen = self.chosen_color_of(ctx).or(match ctx.chosen {
            Chosen::Color(c) => Some(c),
            _ => None,
        });
        if n > 0 && (mana != Mana::Chosen || chosen.is_some()) {
            let m = match mana {
                Mana::Any if early.is_some() => Mana::Colored(early.unwrap_or(Color::White)),
                Mana::Any => {
                    let options: Vec<Choice> = Color::ALL.into_iter().map(Choice::Color).collect();
                    let k = self.choose_mid(p, DecisionKind::ChooseColor, options);
                    Mana::Colored(Color::ALL[k.min(4)])
                }
                Mana::Chosen => Mana::Colored(chosen.unwrap_or(Color::White)),
                m => m,
            };
            for _ in 0..n.min(1000) {
                self.player_mut(p).mana_pool.add(m);
            }
            self.bump();
        }
    }

    /// `Effect::AddManaProduced`.
    pub(in crate::engine::casting) fn add_mana_produced_effect(&mut self, ctx: &EffectCtx) {
        // CR 106.12: a kind of mana the tapped permanent made, the
        // player's choice of several (the one it made most of
        // first).
        let made = self.tapped_produced;
        let mut best = (made.colorless, Mana::Colorless);
        for c in Color::ALL {
            if made.colored[c as usize] > best.0 {
                best = (made.colored[c as usize], Mana::Colored(c));
            }
        }
        if best.0 > 0 {
            let mut kinds: SmallVec<[Mana; 6]> = smallvec::smallvec![best.1];
            if made.colorless > 0 && best.1 != Mana::Colorless {
                kinds.push(Mana::Colorless);
            }
            for c in Color::ALL {
                if made.colored[c as usize] > 0 && best.1 != Mana::Colored(c) {
                    kinds.push(Mana::Colored(c));
                }
            }
            let p = ctx.controller;
            let m = if kinds.len() == 1 {
                best.1
            } else if !kinds.contains(&Mana::Colorless) {
                let options: Vec<Choice> = kinds
                    .iter()
                    .map(|m| match m {
                        Mana::Colored(c) => Choice::Color(*c),
                        _ => Choice::Color(Color::White),
                    })
                    .collect();
                let k = self.choose_mid(p, DecisionKind::ChooseColor, options);
                kinds[k.min(kinds.len() - 1)]
            } else {
                let def = self.source_def(ctx);
                let labels = kinds
                    .iter()
                    .map(|m| match m {
                        Mana::Colored(c) => crate::decision::words(&format!("{c:?}")),
                        _ => "colorless".to_string(),
                    })
                    .collect();
                let options = (0..kinds.len()).map(Choice::Mode).collect();
                let k =
                    self.choose_mid_labeled(p, DecisionKind::ChooseOption { def }, options, labels);
                kinds[k.min(kinds.len() - 1)]
            };
            self.player_mut(p).mana_pool.add(m);
            self.bump();
        }
    }

    /// `Effect::AddManaExiledColors`, `Effect::AddManaColorAmong`, `Effect::AddManaSourceColor`.
    pub(in crate::engine::casting) fn add_mana_exiled_colors_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let p = ctx.controller;
        let colors = if matches!(effect, Effect::AddManaExiledColors) {
            self.exiled_colors(ctx)
        } else {
            self.color_among_choices(effect, p, ctx.source)
        };
        let options: Vec<Choice> = colors.iter().map(Choice::Color).collect();
        let m = match options.len() {
            0 => None,
            1 => Some(options[0].clone()),
            _ => {
                let k = self.choose_mid(p, DecisionKind::ChooseColor, options.clone());
                Some(options[k.min(options.len() - 1)].clone())
            }
        };
        if let Some(Choice::Color(c)) = m {
            self.player_mut(p).mana_pool.add(Mana::Colored(c));
            self.bump();
        }
    }

    /// `Effect::AddManaColorsAmong`, `Effect::AddManaEachExiledColor`.
    pub(in crate::engine::casting) fn add_mana_colors_among_effect(
        &mut self,
        ctx: &EffectCtx,
        effect: &Effect,
    ) {
        let p = ctx.controller;
        let seen = match effect {
            Effect::AddManaColorsAmong(filter) => self.colors_among(p, filter, ctx.source),
            _ => self.exiled_colors(ctx),
        };
        for col in seen.iter() {
            self.player_mut(p).mana_pool.add(Mana::Colored(col));
        }
        if seen.count() > 0 {
            self.bump();
        }
    }

    /// `Effect::AddManaLandCould`.
    pub(in crate::engine::casting) fn add_mana_land_could_effect(
        &mut self,
        ctx: &EffectCtx,
        whose: Who,
        basic: bool,
        any_type: bool,
        gate: bool,
        times: u8,
    ) {
        // CR 106.7: the colors those lands could produce now.
        let p = ctx.controller;
        let n = (times).max(1);
        let k = self.lands_could_produce(p, whose, basic, gate);
        // "any type": colorless too (CR 106.1b; bit 5), offered
        // after the colors so the first option stays a color.
        let mut options: Vec<Choice> = Color::ALL
            .into_iter()
            .filter(|c| k & (1 << (*c as u8)) != 0)
            .map(Choice::Color)
            .collect();
        if any_type && k & (1 << 5) != 0 {
            options.push(Choice::Colorless);
        }
        let c = match options.len() {
            0 => None,
            1 => Some(options[0].clone()),
            n => {
                let i = self.choose_mid(p, DecisionKind::ChooseColor, options.clone());
                Some(options[i.min(n - 1)].clone())
            }
        };
        let mana = match c {
            Some(Choice::Color(c)) => Some(Mana::Colored(c)),
            Some(Choice::Colorless) => Some(Mana::Colorless),
            _ => None,
        };
        if let Some(mana) = mana {
            for _ in 0..n {
                self.player_mut(p).mana_pool.add(mana);
            }
            self.bump();
        }
    }

    /// `Effect::AddManaTwoColors`.
    pub(in crate::engine::casting) fn add_mana_two_colors_effect(
        &mut self,
        ctx: &EffectCtx,
        n: u8,
    ) {
        // One color, then another.
        let p = ctx.controller;
        let options: Vec<Choice> = Color::ALL.into_iter().map(Choice::Color).collect();
        let k = self.choose_mid(p, DecisionKind::ChooseColor, options);
        let first = Color::ALL[k.min(4)];
        let rest: Vec<Color> = Color::ALL.into_iter().filter(|c| *c != first).collect();
        let options: Vec<Choice> = rest.iter().copied().map(Choice::Color).collect();
        let k = self.choose_mid(p, DecisionKind::ChooseColor, options);
        let second = rest[k.min(rest.len() - 1)];
        for c in [first, second] {
            for _ in 0..n {
                self.player_mut(p).mana_pool.add(Mana::Colored(c));
            }
        }
        self.bump();
    }

    /// `Effect::AddManaCombination`.
    pub(in crate::engine::casting) fn add_mana_combination_effect(
        &mut self,
        ctx: &EffectCtx,
        count: Num,
        colors: ColorSet,
        different: bool,
    ) {
        // CR 106.1b: each mana's color is chosen as it is added.
        let p = ctx.controller;
        let mut left = colors;
        let n = self.eval_num(count, ctx).min(1000);
        for _ in 0..n {
            let options: Vec<Choice> = left.iter().map(Choice::Color).collect();
            let Some(&Choice::Color(c)) = (match options.len() {
                0 => None,
                1 => options.first(),
                n => {
                    let k = self.choose_mid(p, DecisionKind::ChooseColor, options.clone());
                    options.get(k.min(n - 1))
                }
            }) else {
                break;
            };
            if different {
                left = ColorSet::of(left.iter().filter(|x| *x != c));
            }
            self.player_mut(p).mana_pool.add(Mana::Colored(c));
        }
        self.bump();
    }

    /// `Effect::AddManaOneOfTimes`.
    pub(in crate::engine::casting) fn add_mana_one_of_times_effect(
        &mut self,
        ctx: &EffectCtx,
        colors: crate::mana::ColorSet,
        count: Num,
    ) {
        // One color chosen, then that much of it.
        let p = ctx.controller;
        let n = self.eval_num(count, ctx).min(1000);
        let options: Vec<Choice> = colors.iter().map(Choice::Color).collect();
        let c = match options.len() {
            0 => None,
            1 => options.first().cloned(),
            k => {
                let i = self.choose_mid(p, DecisionKind::ChooseColor, options.clone());
                options.get(i.min(k - 1)).cloned()
            }
        };
        if let Some(Choice::Color(c)) = c
            && n > 0
        {
            for _ in 0..n {
                self.player_mut(p).mana_pool.add(Mana::Colored(c));
            }
            self.bump();
        }
    }

    /// `Effect::DoublePool`.
    pub(in crate::engine::casting) fn double_pool_effect(&mut self, ctx: &EffectCtx) {
        // "Double the amount of each type of unspent mana you have."
        // Ruling: "Any restrictions on the unspent mana aren't copied": as
        // much mana again, which can be spent on anything (CR 106.6).
        let p = ctx.controller;
        let held = self.restricted_pool_of(p);
        let pool = &mut self.player_mut(p).mana_pool;
        for n in &mut pool.colored {
            *n = n.saturating_mul(2);
        }
        pool.colorless = pool.colorless.saturating_mul(2);
        for c in Color::ALL {
            pool.add_n(Mana::Colored(c), held.colored[c as usize]);
        }
        pool.add_n(Mana::Colorless, held.colorless);
        self.bump();
    }

    /// `Effect::SpendOnly`.
    pub(in crate::engine::casting) fn spend_only_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effects: &[Effect],
        restriction: &ManaRestriction,
    ) {
        let p = ctx.controller;
        let before = self.player(p).mana_pool;
        for e in effects {
            self.apply_effect(ctx, e);
        }
        let r = Box::new(self.filled_restriction(restriction, ctx.source));
        let after = self.player(p).mana_pool;
        let mut made: SmallVec<[Mana; 8]> = SmallVec::new();
        for (c, color) in Color::ALL.into_iter().enumerate() {
            for _ in 0..after.colored[c].saturating_sub(before.colored[c]) {
                made.push(Mana::Colored(color));
            }
        }
        for _ in 0..after.colorless.saturating_sub(before.colorless) {
            made.push(Mana::Colorless);
        }
        // The mana goes into the pool restricted (CR 106.6).
        self.player_mut(p).mana_pool = before.min_each(&after);
        for mana in made {
            self.restricted_pool.push(crate::state::RestrictedMana {
                player: p,
                mana,
                restriction: r.clone(),
                rider: None,
                turn: false,
            });
        }
        self.bump();
    }

    /// `Effect::SpendRider`.
    pub(in crate::engine::casting) fn spend_rider_effect(
        &mut self,
        ctx: &mut EffectCtx,
        effects: &[Effect],
        spells: &ObjFilter,
        ability: AbilityId,
        at_once: bool,
    ) {
        let p = ctx.controller;
        let before = self.player(p).mana_pool;
        for e in effects {
            self.apply_effect(ctx, e);
        }
        let after = self.player(p).mana_pool;
        let mut made: SmallVec<[Mana; 8]> = SmallVec::new();
        for (c, color) in Color::ALL.into_iter().enumerate() {
            for _ in 0..after.colored[c].saturating_sub(before.colored[c]) {
                made.push(Mana::Colored(color));
            }
        }
        for _ in 0..after.colorless.saturating_sub(before.colorless) {
            made.push(Mana::Colorless);
        }
        self.player_mut(p).mana_pool = before.min_each(&after);
        let (any, rider) = self.rider_mana(ctx.source, spells, ability, at_once);
        for mana in made {
            self.restricted_pool.push(crate::state::RestrictedMana {
                player: p,
                mana,
                restriction: any.clone(),
                rider: Some(rider.clone()),
                turn: false,
            });
        }
        self.bump();
    }

    /// The restriction and the rider of mana `Effect::SpendRider` of
    /// `source` adds.
    pub(in crate::engine::casting) fn rider_mana(
        &self,
        source: ObjId,
        spells: &ObjFilter,
        ability: AbilityId,
        at_once: bool,
    ) -> (Box<ManaRestriction>, Box<crate::state::ManaRider>) {
        // Spendable on anything: a restriction that bars no spell, and so
        // no cost of anything else.
        let any = Box::new(crate::card::ManaRestriction {
            spells: None,
            abilities: true,
            ability_source: None,
            foretell: true,
            disturb: false,
            wording: crate::card::SpendWording::CantCast,
            plural: crate::card::SpendPlural::One,
            bare: false,
            ways: crate::card::SpendWays(0),
            x_spells: None,
        });
        let def = self
            .objects
            .get(source)
            .map_or(crate::card::CardRef(0), |o| o.def);
        let rider = Box::new(crate::state::ManaRider {
            at_once,
            spells: (*spells).clone(),
            ability,
            source,
            def,
        });
        (any, rider)
    }

    /// `Effect::KeepMana`.
    pub(in crate::engine::casting) fn keep_mana_effect(
        &mut self,
        ctx: &mut EffectCtx,
        inner: &[Effect],
    ) {
        let before = self.player(ctx.controller).mana_pool;
        let restricted = self.restricted_pool.len();
        for e in inner {
            self.apply_effect(ctx, e);
        }
        // Restricted mana it adds is kept too ("This mana can't be
        // spent to cast nonartifact spells. Until end of turn, you
        // don't lose this mana ...", Karn, Legacy Reforged).
        for u in self.restricted_pool.iter_mut().skip(restricted) {
            u.turn = true;
        }
        let ps = self.player_mut(ctx.controller);
        let after = ps.mana_pool;
        for c in 0..5 {
            ps.turn_mana.colored[c] += after.colored[c].saturating_sub(before.colored[c]);
        }
        ps.turn_mana.colorless += after.colorless.saturating_sub(before.colorless);
    }

    /// `Effect::Firebend`.
    pub(in crate::engine::casting) fn firebend_effect(&mut self, ctx: &EffectCtx, n: Num) {
        let n = self.eval_num(n, ctx);
        let ps = self.player_mut(ctx.controller);
        ps.mana_pool.colored[crate::mana::Color::Red as usize] += n;
        ps.combat_mana += n;
        self.bump();
        // CR 702.189b: a firebending ability resolved.
        self.note_bend(ctx.controller, crate::card::KeywordAction::Firebend);
    }
}

/// What only this family calls.
impl GameState {
    /// The chosen values in `r` filled in from `source` ("a creature spell
    /// of the chosen type").
    pub(in crate::engine::casting) fn filled_restriction(
        &self,
        r: &crate::card::ManaRestriction,
        source: ObjId,
    ) -> crate::card::ManaRestriction {
        let chosen = r.spells.as_ref().is_some_and(|f| f.chosen)
            || r.ability_source.as_ref().is_some_and(|f| f.chosen);
        let mut out = r.clone();
        if chosen {
            let c = self
                .objects
                .get(source)
                .map(|o| o.chosen)
                .unwrap_or_default();
            let fill = |f: &crate::card::ObjFilter| {
                if f.chosen {
                    f.with_chosen(c, &self.pool)
                } else {
                    f.clone()
                }
            };
            out.spells = r.spells.as_ref().map(fill);
            out.ability_source = r.ability_source.as_ref().map(fill);
        }
        out
    }
}
