use crate::Process;
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    Group(usize),
    Process(usize, Option<usize>),
}

pub struct Group {
    pub total: Process,
    pub members: Vec<usize>,
    pub path: String,
}

#[derive(Default)]
pub struct Groups {
    pub flat: bool,
    pub open: HashSet<String>,
    pub focus: Option<String>,
    pub groups: Vec<Group>,
    pub visible: Vec<Item>,
}

fn compare(a: &Process, b: &Process, column: usize, descending: bool) -> Ordering {
    let ord = match column {
        0 => a.name.cmp(&b.name),
        1 => a.key.0.cmp(&b.key.0),
        2 => a.cpu.total_cmp(&b.cpu),
        3 => a.rss.cmp(&b.rss),
        4 => a.input.cmp(&b.input),
        5 => a.output.cmp(&b.output),
        6 => a.peers.cmp(&b.peers),
        _ => a.private.cmp(&b.private),
    };
    (if descending { ord.reverse() } else { ord }).then(a.key.0.cmp(&b.key.0))
}

impl Groups {
    pub fn clear(&mut self) {
        self.visible.clear();
        self.groups.clear();
        self.focus = None;
    }

    pub fn get<'a>(&'a self, rows: &'a [Process], item: Item) -> &'a Process {
        match item {
            Item::Process(i, _) => &rows[i],
            Item::Group(g) => &self.groups[g].total,
        }
    }

    pub fn rebuild(&mut self, rows: &[Process], column: usize, descending: bool, filtered: bool) {
        self.visible.clear();
        self.groups.clear();
        let mut paths = HashMap::<String, usize>::new();
        let mut top = Vec::with_capacity(rows.len());
        for (i, p) in rows.iter().enumerate() {
            if self.flat || p.path.is_empty() {
                top.push(Item::Process(i, None));
                continue;
            }
            let key = p.path.to_lowercase();
            let slot = *paths.entry(key).or_insert_with(|| {
                top.push(Item::Process(i, None));
                top.len() - 1
            });
            let g = match top[slot] {
                Item::Process(first, _) if first == i => continue,
                Item::Process(first, _) => {
                    let id = self.groups.len();
                    let mut total = rows[first].clone();
                    total.key = crate::Key(total.key.0, 0);
                    self.groups.push(Group {
                        path: total.path.to_lowercase(),
                        total,
                        members: vec![first],
                    });
                    top[slot] = Item::Group(id);
                    id
                }
                Item::Group(g) => g,
            };
            let group = &mut self.groups[g];
            let t = &mut group.total;
            t.key.0 = t.key.0.min(p.key.0);
            t.cpu += p.cpu;
            t.rss += p.rss;
            t.private += p.private;
            t.input += p.input;
            t.output += p.output;
            t.peers += p.peers;
            group.members.push(i);
        }
        if !self.flat && !filtered {
            self.open.retain(|path| paths.contains_key(path));
        }
        if self
            .focus
            .as_ref()
            .is_some_and(|path| !self.groups.iter().any(|g| g.path == *path))
        {
            self.focus = None;
        }
        let cmp = |a: &Process, b: &Process| compare(a, b, column, descending);
        top.sort_unstable_by(|a, b| cmp(self.get(rows, *a), self.get(rows, *b)));
        for item in top {
            self.visible.push(item);
            if let Item::Group(id) = item {
                let g = &mut self.groups[id];
                if self.open.contains(&g.path) {
                    g.members.sort_unstable_by(|&a, &b| cmp(&rows[a], &rows[b]));
                    self.visible
                        .extend(g.members.iter().map(|&i| Item::Process(i, Some(id))));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn process(pid: u32, path: &str, cpu: f32) -> Process {
        Process {
            key: crate::Key(pid, 123),
            name: "opera.exe".into(),
            path: path.into(),
            cpu,
            rss: 10,
            private: 8,
            input: 3,
            output: 4,
            peers: 2,
            ..Default::default()
        }
    }
    #[test]
    fn totals_sort_above_single_and_members_keep_real_ids() {
        let rows = [
            process(4, "C:\\Opera.exe", 3.),
            process(2, "c:\\opera.exe", 5.),
            process(1, "D:\\opera.exe", 7.),
        ];
        let mut tree = Groups::default();
        tree.rebuild(&rows, 2, true, false);
        assert_eq!(tree.visible, [Item::Group(0), Item::Process(2, None)]);
        let total = tree.get(&rows, tree.visible[0]);
        assert_eq!(
            (
                total.cpu,
                total.rss,
                total.private,
                total.input,
                total.output,
                total.peers
            ),
            (8., 20, 16, 6, 8, 4)
        );
        tree.open.insert(tree.groups[0].path.clone());
        tree.rebuild(&rows, 2, true, false);
        assert_eq!(tree.get(&rows, tree.visible[1]).key, rows[1].key);
        assert_eq!(tree.get(&rows, tree.visible[2]).key, rows[0].key);
        tree.rebuild(&rows, 2, false, false);
        assert_eq!(tree.visible[0], Item::Process(2, None));
        tree.flat = true;
        tree.rebuild(&rows, 1, false, false);
        assert_eq!(
            tree.visible,
            [
                Item::Process(2, None),
                Item::Process(1, None),
                Item::Process(0, None)
            ]
        );
    }
    #[test]
    fn inaccessible_paths_and_pid_search_stay_individual() {
        let rows = [
            process(1, "", 1.),
            process(2, "", 1.),
            process(3, "a.exe", 1.),
            process(4, "a.exe", 1.),
        ];
        let mut tree = Groups::default();
        tree.open.insert("a.exe".into());
        tree.rebuild(&rows, 2, true, false);
        assert_eq!(tree.visible.len(), 5);
        tree.rebuild(&rows[2..3], 2, true, true);
        assert_eq!(tree.visible, [Item::Process(0, None)]);
        assert!(tree.open.contains("a.exe"));
        tree.rebuild(&rows[..2], 2, true, false);
        assert!(tree.open.is_empty());
    }
}
