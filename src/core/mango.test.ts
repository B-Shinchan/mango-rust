import test from 'node:test';
import assert from 'node:assert/strict';
import { arrangeLayout, LAYOUT_LIST, layoutFromName } from './layout';
import { DwindleTree } from './dwindle';
import { ScrollerState, tagScrollerDefaultsFromConfig } from './scroll';
import { TagSet } from './tags';
import { DesktopEngine } from './desktop';
import { executeMmsgCommand } from './ipc';
import { parseMangoConfig, serializeMangoToml } from './config';
import { DEFAULT_LAYOUT_CONFIG, type LayoutConfig, type LayoutName, type Rect } from './types';

function tupleGeometry(layout: LayoutName, count: number): Array<[number, number, number, number]> {
  return arrangeLayout(layout, { w: 1280, h: 800 }, count).map((r) => [r.x, r.y, r.w, r.h]);
}

function rectFor(rects: Array<[number, Rect]>, id: number): Rect {
  const match = rects.find(([cid]) => cid === id);
  assert.ok(match, `expected geometry for client ${id}`);
  return match[1];
}

test('tile layout matches Mango 0.19.13 upstream geometry', () => {
  assert.deepEqual(tupleGeometry('tile', 3), [
    [10, 10, 701, 780],
    [716, 10, 554, 387],
    [716, 402, 554, 388],
  ]);
});

test('right_tile, vertical_tile, deck, center_tile, grid, and fair match upstream Rust tests', () => {
  assert.deepEqual(tupleGeometry('right_tile', 3), [
    [569, 10, 701, 780],
    [10, 10, 554, 387],
    [10, 402, 554, 388],
  ]);
  assert.deepEqual(tupleGeometry('vertical_tile', 3), [
    [10, 10, 1265, 437],
    [10, 452, 630, 338],
    [645, 452, 630, 338],
  ]);
  assert.deepEqual(tupleGeometry('deck', 3), [
    [10, 10, 693, 780],
    [708, 10, 562, 780],
    [708, 10, 562, 780],
  ]);
  assert.deepEqual(tupleGeometry('vertical_deck', 3), [
    [10, 10, 1260, 429],
    [10, 444, 1260, 346],
    [10, 444, 1260, 346],
  ]);
  assert.deepEqual(tupleGeometry('center_tile', 4), [
    [295, 10, 690, 780],
    [990, 10, 280, 387],
    [10, 10, 280, 780],
    [990, 402, 280, 388],
  ]);
  assert.deepEqual(tupleGeometry('grid', 1), [[73, 49, 1134, 702]]);
  assert.deepEqual(tupleGeometry('grid', 2), [
    [10, 156, 627, 507],
    [642, 156, 627, 507],
  ]);
  assert.deepEqual(tupleGeometry('grid', 5), [
    [10, 10, 416, 387],
    [431, 10, 416, 387],
    [853, 10, 416, 387],
    [220, 402, 416, 387],
    [642, 402, 416, 387],
  ]);
  assert.deepEqual(tupleGeometry('fair', 5), [
    [10, 10, 416, 780],
    [431, 10, 416, 387],
    [431, 402, 416, 387],
    [853, 10, 416, 387],
    [853, 402, 416, 387],
  ]);
  assert.deepEqual(tupleGeometry('vertical_fair', 3), [
    [10, 10, 1260, 387],
    [10, 402, 627, 387],
    [642, 402, 627, 387],
  ]);
});

test('custom gaps and smart_gaps match upstream geometry', () => {
  const cfg: LayoutConfig = {
    ...DEFAULT_LAYOUT_CONFIG,
    gapInnerHorizontal: 20,
    gapInnerVertical: 16,
    gapOuterHorizontal: 40,
    gapOuterVertical: 30,
    smartGaps: true,
    defaultMasterFactor: 0.6,
    defaultMasterCount: 1,
  };
  assert.deepEqual(arrangeLayout('tile', { w: 1280, h: 800 }, 1, cfg)[0], {
    x: 0,
    y: 0,
    w: 1280,
    h: 800,
  });
  const two = arrangeLayout('tile', { w: 1280, h: 800 }, 2, cfg);
  assert.deepEqual(two[0], { x: 40, y: 30, w: 760, h: 740 });
  assert.deepEqual(two[1], { x: 820, y: 30, w: 420, h: 740 });
});

test('dwindle tree incremental splits, manual equal strips, and close promotion match upstream', () => {
  const cfg: LayoutConfig = { ...DEFAULT_LAYOUT_CONFIG, dwindleSplitRatio: 0.6 };
  const area: Rect = { x: 10, y: 10, w: 1900, h: 1060 };
  const tree = new DwindleTree();
  const r1 = tree.syncAndArrange(area, 10, 10, [[1, { x: 0, y: 0, w: 0, h: 0 }]], 1, null, { x: 0, y: 0 }, cfg);
  assert.deepEqual(rectFor(r1, 1), area);

  const r2 = tree.syncAndArrange(
    area,
    10,
    10,
    [
      [2, { x: 0, y: 0, w: 0, h: 0 }],
      [1, rectFor(r1, 1)],
    ],
    2,
    1,
    { x: 0, y: 0 },
    cfg,
  );
  assert.deepEqual(rectFor(r2, 1), { x: 10, y: 10, w: 1135, h: 1060 });
  assert.deepEqual(rectFor(r2, 2), { x: 1155, y: 10, w: 755, h: 1060 });

  const r3 = tree.syncAndArrange(
    area,
    10,
    10,
    [
      [3, { x: 0, y: 0, w: 0, h: 0 }],
      [2, rectFor(r2, 2)],
      [1, rectFor(r2, 1)],
    ],
    3,
    2,
    { x: 0, y: 0 },
    cfg,
  );
  assert.deepEqual(rectFor(r3, 2), { x: 1155, y: 10, w: 755, h: 631 });
  assert.deepEqual(rectFor(r3, 3), { x: 1155, y: 651, w: 755, h: 419 });
});

test('scroller horizontal/vertical strip, overspread, and stacking match upstream', () => {
  const cfg: LayoutConfig = {
    ...DEFAULT_LAYOUT_CONFIG,
    scrollerStructs: 20,
    scrollerDefaultProportion: 0.75,
    scrollerDefaultProportionSingle: 0.9,
    scrollerIgnoreProportionSingle: false,
    scrollerPreferOverspread: true,
  };
  const bounds: Rect = { x: 0, y: 0, w: 1920, h: 1080 };
  const defaults = tagScrollerDefaultsFromConfig(cfg);
  const st = new ScrollerState();
  const h1 = st.syncAndArrange('horizontal', bounds, bounds, [[1, { x: 0, y: 0, w: 0, h: 0 }]], 1, null, cfg, defaults);
  assert.deepEqual(rectFor(h1, 1), { x: 105, y: 10, w: 1710, h: 1060 });

  const h2 = st.syncAndArrange(
    'horizontal',
    bounds,
    bounds,
    [
      [2, { x: 0, y: 0, w: 0, h: 0 }],
      [1, rectFor(h1, 1)],
    ],
    2,
    1,
    cfg,
    defaults,
  );
  assert.equal(rectFor(h2, 2).x, 494);
  assert.equal(rectFor(h2, 2).w, 1406);
  assert.ok(rectFor(h2, 1).x < 0);

  assert.equal(st.stackInDirection(2, 'horizontal', 'left'), true);
  assert.equal(st.stacks.length, 1);
  assert.deepEqual(st.stripOrder(), [1, 2]);
});

test('TagSet 31-bit bitmask parsing, toggling, and wrapping shift match rust/tags.rs', () => {
  const tags = TagSet.parse('1|16|31');
  assert.ok(tags);
  assert.equal(tags.within(31), true);
  assert.equal(tags.within(30), false);
  assert.deepEqual(tags.numbers(), [1, 16, 31]);
  assert.equal(TagSet.parse('0'), null);
  assert.equal(TagSet.parse('32'), null);

  const single = TagSet.single(8);
  assert.equal(single.toggle(single).bits, single.bits);

  const highest = TagSet.single(30);
  assert.equal(highest.shift('next', 31, 31, false), null);
  assert.equal(highest.shift('next', 31, 31, true)?.bits, TagSet.FIRST.bits);
  assert.equal(TagSet.FIRST.shift('previous', 31, 31, true)?.bits, highest.bits);
});

test('mmsg IPC queries and dispatches mutate DesktopEngine accurately', () => {
  const desktop = DesktopEngine.createDemo();
  assert.equal(LAYOUT_LIST.length, 14);
  assert.equal(layoutFromName('dwindle'), 'dwindle');

  const clientsRes = executeMmsgCommand(desktop, 'get all-clients');
  assert.equal(clientsRes.ok, true);
  assert.ok(Array.isArray(clientsRes.response.clients));
  assert.equal((clientsRes.response.clients as unknown[]).length, 7);

  const setLayoutRes = executeMmsgCommand(desktop, 'dispatch setlayout,dwindle');
  assert.equal(setLayoutRes.ok, true);
  assert.equal(desktop.activeLayoutFor('MANGO-NESTED-1'), 'dwindle');

  const viewRes = executeMmsgCommand(desktop, 'dispatch view,1|3');
  assert.equal(viewRes.ok, true);
  assert.deepEqual(desktop.viewFor('MANGO-NESTED-1').numbers(), [1, 3]);

  const badTag = executeMmsgCommand(desktop, 'dispatch view,15');
  assert.equal(badTag.ok, false);
});

test('config parser validates applied options, deferred keys, and invalid values', () => {
  const toml = serializeMangoToml(DEFAULT_LAYOUT_CONFIG);
  const parsed = parseMangoConfig(toml);
  assert.equal(
    parsed.diagnostics.filter((d) => d.severity === 'error').length,
    0,
  );
  assert.equal(parsed.config.gapOuterHorizontal, 10);
  assert.equal(parsed.config.tagRules.length, 3);

  const broken = parseMangoConfig(`
[global]
gap_inner_horizontal = -5
smart_gaps = 1
blur = 1
`);
  assert.equal(broken.config.smartGaps, true);
  assert.equal(broken.diagnostics.filter((d) => d.severity === 'error').length, 1);
  assert.equal(broken.diagnostics.filter((d) => d.severity === 'deferred').length, 1);
});
