//! The order of a workspace's terminals, which the project list is drawn from: a section's
//! projects stay together, and so do a project's terminals, each where it first appears.
//! Dragging in the list moves terminals here, then `tidy` puts the rest back in shape.

/// Where a terminal sits in the list: the section its project is filed under, and its project
/// (group).
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub section: Option<String>,
    pub group: Option<String>,
}

/// The order (positions in `slots`) that keeps each section's terminals together, and within it
/// each group's, where each first appears; otherwise the order is kept. The terminals in no group
/// are one project too.
pub fn tidy(slots: &[Slot]) -> Vec<usize> {
    let first = |pred: &dyn Fn(&Slot) -> bool, i: usize| slots.iter().position(pred).unwrap_or(i);
    // A terminal's project: the first terminal in its group, or in no group.
    let project = |i: usize| match &slots[i].group {
        Some(g) => first(&|s| s.group.as_ref() == Some(g), i),
        None => first(&|s| s.group.is_none(), i),
    };
    let block = |i: usize| match &slots[i].section {
        Some(sec) => first(&|s| s.section.as_ref() == Some(sec), i),
        None => project(i),
    };
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by_key(|&i| (block(i), project(i), i));
    order
}

/// The order after moving the terminals at positions `moving` (keeping their order) to just
/// before position `to.0`, or just after it when `to.1` is true; to the end when `to` is None.
/// Moving next to one of the moved terminals changes nothing.
pub fn move_to(n: usize, moving: &[usize], to: Option<(usize, bool)>) -> Vec<usize> {
    if to.is_some_and(|(t, _)| moving.contains(&t)) {
        return (0..n).collect();
    }
    let rest: Vec<usize> = (0..n).filter(|i| !moving.contains(i)).collect();
    let at = match to {
        Some((t, after)) => rest.iter().position(|&i| i == t).map_or(rest.len(), |p| p + after as usize),
        None => rest.len(),
    };
    rest[..at].iter().chain(moving).chain(&rest[at..]).copied().collect()
}

/// The place just after the last of `members` (positions in a list of `n`), or the end when there
/// are none: where a new terminal joins its project.
pub fn after_last(members: &[usize], n: usize) -> usize {
    members.iter().max().map_or(n, |&i| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(spec: &[(&str, &str)]) -> Vec<Slot> {
        let opt = |s: &str| (!s.is_empty()).then(|| s.to_string());
        spec.iter().map(|(sec, g)| Slot { section: opt(sec), group: opt(g) }).collect()
    }

    #[test]
    fn keeps_groups_and_sections_together_where_they_first_appear() {
        // 0 and 3 are one project, 2 another, both under section s; 1 and 4 are in no group.
        let s = slots(&[("s", "a"), ("", ""), ("s", "b"), ("s", "a"), ("", "")]);
        assert_eq!(tidy(&s), vec![0, 3, 2, 1, 4]);
        let s = slots(&[("", ""), ("", "a"), ("", ""), ("", "a")]);
        assert_eq!(tidy(&s), vec![0, 2, 1, 3], "the terminals in no group are one project");
    }

    #[test]
    fn tidy_leaves_a_tidy_order_alone() {
        let s = slots(&[("s", "a"), ("s", "a"), ("s", "b"), ("", "c"), ("", "")]);
        assert_eq!(tidy(&s), vec![0, 1, 2, 3, 4]);
        assert_eq!(tidy(&[]), Vec::<usize>::new());
    }

    #[test]
    fn a_new_terminal_goes_after_its_projects_last_one() {
        assert_eq!(after_last(&[0, 1, 2], 5), 3, "after the last, whichever is active");
        assert_eq!(after_last(&[3, 4], 5), 5);
        assert_eq!(after_last(&[], 5), 5, "a project with no terminals: the end");
    }

    #[test]
    fn moves_terminals_before_after_or_to_the_end() {
        assert_eq!(move_to(5, &[3, 4], Some((1, false))), vec![0, 3, 4, 1, 2]);
        assert_eq!(move_to(5, &[0], Some((2, true))), vec![1, 2, 0, 3, 4]);
        assert_eq!(move_to(5, &[1, 2], None), vec![0, 3, 4, 1, 2]);
        assert_eq!(move_to(3, &[1], Some((1, true))), vec![0, 1, 2], "next to itself: no change");
        assert_eq!(move_to(3, &[], Some((0, false))), vec![0, 1, 2]);
    }
}
