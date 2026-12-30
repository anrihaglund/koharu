//! The order a reader of Japanese comics reads a page's lettering in: rows top
//! to bottom, and within a row right to left.

/// How far two boxes shrink from each side, as a share of their size,
/// before their extents count as overlapping: none at first, then more
/// each time they still overlap both ways, so boxes that only overlap at
/// their edges still separate. At a half, a box is its centre.
const EROSIONS: [f32; 6] = [0.0, 0.1, 0.2, 0.3, 0.4, 0.5];

/// The indices of `boxes`, each `x0, y0, x1, y1`, in reading order.
pub(super) fn reading_order(boxes: &[[f32; 4]]) -> Vec<usize> {
    cut(boxes, (0..boxes.len()).collect())
}

/// `items` in reading order: split at gutters into rows read top to bottom,
/// or else into columns read right to left, and each part in turn the same
/// way. Where no gutter crosses them, they're ordered pair by pair.
fn cut(boxes: &[[f32; 4]], items: Vec<usize>) -> Vec<usize> {
    if items.len() < 2 {
        return items;
    }
    let extent = |index: usize, axis: usize| (boxes[index][axis], boxes[index][axis + 2]);
    let rows = split(&items, |index| extent(index, 1));
    if rows.len() > 1 {
        return rows.into_iter().flat_map(|row| cut(boxes, row)).collect();
    }
    let columns = split(&items, |index| extent(index, 0));
    if columns.len() > 1 {
        return columns
            .into_iter()
            .rev()
            .flat_map(|column| cut(boxes, column))
            .collect();
    }
    pairwise(boxes, items)
}

/// `items` read one at a time, each the one the fewest unread items come
/// before, so a cycle in the pairwise order still yields every item once.
fn pairwise(boxes: &[[f32; 4]], mut items: Vec<usize>) -> Vec<usize> {
    let centre = |index: usize| {
        let [x1, y1, x2, y2] = boxes[index];
        ((x1 + x2) / 2.0, (y1 + y2) / 2.0)
    };
    let mut order = Vec::with_capacity(items.len());
    while !items.is_empty() {
        let earlier = |item: usize| {
            items
                .iter()
                .filter(|&&other| other != item && before(boxes, other, item))
                .count()
        };
        let next = (0..items.len())
            .min_by(|&left, &right| {
                let (left, right) = (items[left], items[right]);
                earlier(left).cmp(&earlier(right)).then_with(|| {
                    let ((left_x, left_y), (right_x, right_y)) = (centre(left), centre(right));
                    left_y.total_cmp(&right_y).then(right_x.total_cmp(&left_x))
                })
            })
            .expect("items isn't empty");
        order.push(items.remove(next));
    }
    order
}

/// Whether `first` is read before `second`: the one above, or else the one
/// to the right, at the smallest erosion that separates them; or else the
/// one whose centre is higher, then further right.
fn before(boxes: &[[f32; 4]], first: usize, second: usize) -> bool {
    let (a, b) = (boxes[first], boxes[second]);
    for erosion in EROSIONS {
        let erode = |[x1, y1, x2, y2]: [f32; 4]| {
            let (dx, dy) = ((x2 - x1).max(0.0) * erosion, (y2 - y1).max(0.0) * erosion);
            [x1 + dx, y1 + dy, x2 - dx, y2 - dy]
        };
        let (a, b) = (erode(a), erode(b));
        if a[3] <= b[1] || b[3] <= a[1] {
            return a[3] <= b[1];
        }
        if a[0] >= b[2] || b[0] >= a[2] {
            return a[0] >= b[2];
        }
    }
    let (ay, by) = (a[1] + a[3], b[1] + b[3]);
    if ay != by {
        return ay < by;
    }
    a[0] + a[2] > b[0] + b[2]
}

/// `items` in groups whose extents chain into one, in order along the axis.
fn split(items: &[usize], extent: impl Fn(usize) -> (f32, f32)) -> Vec<Vec<usize>> {
    let mut sorted = items.to_vec();
    sorted.sort_by(|&left, &right| extent(left).0.total_cmp(&extent(right).0));
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut end = f32::NEG_INFINITY;
    for item in sorted {
        let (start, item_end) = extent(item);
        match groups.last_mut() {
            Some(group) if start < end => group.push(item),
            _ => groups.push(vec![item]),
        }
        end = end.max(item_end);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::reading_order;

    #[test]
    fn lettering_reads_top_to_bottom_then_right_to_left() {
        // A title, two columns of a row below it, and a credit.
        let boxes = [
            [500.0, 960.0, 780.0, 990.0],
            [300.0, 330.0, 380.0, 880.0],
            [700.0, 330.0, 780.0, 580.0],
            [690.0, 570.0, 770.0, 880.0],
            [500.0, 10.0, 700.0, 50.0],
        ];

        assert_eq!(reading_order(&boxes), [4, 2, 3, 1, 0]);
    }
}
