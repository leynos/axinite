import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const source = readFileSync('src/channels/web/static/app.js', 'utf8');
const helperStart = source.indexOf('function selectedSkillBundleFile');
const helperEnd = source.indexOf('/**\n * Install the `.skill` bundle', helperStart);

assert.notEqual(helperStart, -1, 'bundle upload helper functions should exist');
assert.notEqual(helperEnd, -1, 'bundle upload helper block should end before the form handler');

class FakeFormData {
  constructor() {
    this.entries = [];
  }

  append(name, value) {
    this.entries.push([name, value]);
  }
}

const helpers = new vm.Script(`
${source.slice(helperStart, helperEnd)}
({
  selectedSkillBundleFile,
  isSkillBundleFilename,
  buildSkillBundleInstallRequest,
});
`).runInNewContext({ FormData: FakeFormData });

const formHandlerStart = source.indexOf('function installSkillBundleFromForm');
const formHandlerEnd = source.indexOf('\n// Wire up Enter key', formHandlerStart + 1);
const formHandlerSrc = source.slice(
  formHandlerStart,
  formHandlerEnd === -1 ? undefined : formHandlerEnd,
);

test('selectedSkillBundleFile returns the first selected file', () => {
  const first = { name: 'deploy-docs.skill' };
  const second = { name: 'other.skill' };

  assert.equal(helpers.selectedSkillBundleFile({ files: [first, second] }), first);
});

test('selectedSkillBundleFile returns null when no file is selected', () => {
  assert.equal(helpers.selectedSkillBundleFile(null), null);
  assert.equal(helpers.selectedSkillBundleFile({ files: [] }), null);
});

test('isSkillBundleFilename only accepts .skill filenames', () => {
  assert.equal(helpers.isSkillBundleFilename('deploy-docs.skill'), true);
  assert.equal(helpers.isSkillBundleFilename('deploy-docs.zip'), false);
  assert.equal(helpers.isSkillBundleFilename(''), false);
  assert.equal(helpers.isSkillBundleFilename(null), false);
});

test('buildSkillBundleInstallRequest creates a multipart install request', () => {
  const file = { name: 'deploy-docs.skill' };
  const request = helpers.buildSkillBundleInstallRequest(file);

  assert.equal(request.method, 'POST');
  assert.deepEqual(Object.entries(request.headers), [['X-Confirm-Action', 'true']]);
  assert.equal(request.body.entries.length, 1);
  assert.equal(request.body.entries[0][0], 'bundle');
  assert.equal(request.body.entries[0][1], file);
});

for (const [label, fileInput] of [
  ['no file is selected', { files: [] }],
  ['non-.skill filename', { files: [{ name: 'bundle.zip' }], value: '' }],
]) {
  test(`installSkillBundleFromForm shows toast and returns early when ${label}`, () => {
    const calls = { showToast: [] };
    const ctx = {
      document: { getElementById: () => fileInput },
      confirm: () => true,
      apiFetch: async () => ({}),
      showToast: (msg, type) => calls.showToast.push({ msg, type }),
      loadSkills: () => {},
      FormData: FakeFormData,
      selectedSkillBundleFile: helpers.selectedSkillBundleFile,
      isSkillBundleFilename: helpers.isSkillBundleFilename,
      buildSkillBundleInstallRequest: helpers.buildSkillBundleInstallRequest,
    };
    new vm.Script(formHandlerSrc + '\n installSkillBundleFromForm();').runInNewContext(ctx);
    assert.equal(calls.showToast.length, 1);
    assert.equal(calls.showToast[0].type, 'error');
  });
}

test('installSkillBundleFromForm returns early when user cancels confirm', () => {
  let fetchCalled = false;
  const ctx = {
    document: { getElementById: () => ({ files: [{ name: 'deploy-docs.skill' }], value: '' }) },
    confirm: () => false,
    apiFetch: async () => { fetchCalled = true; return {}; },
    showToast: () => {},
    loadSkills: () => {},
    FormData: FakeFormData,
    selectedSkillBundleFile: helpers.selectedSkillBundleFile,
    isSkillBundleFilename: helpers.isSkillBundleFilename,
    buildSkillBundleInstallRequest: helpers.buildSkillBundleInstallRequest,
  };
  new vm.Script(formHandlerSrc + '\n installSkillBundleFromForm();').runInNewContext(ctx);
  assert.equal(fetchCalled, false);
});

test('installSkillBundleFromForm calls apiFetch and shows success toast on install', async () => {
  const calls = { showToast: [], loadSkills: 0 };
  const input = { files: [{ name: 'deploy-docs.skill' }], value: 'initial' };
  const ctx = {
    document: { getElementById: () => input },
    confirm: () => true,
    apiFetch: async (_url, _req) => ({ success: true }),
    showToast: (msg, type) => calls.showToast.push({ msg, type }),
    loadSkills: () => { calls.loadSkills += 1; },
    FormData: FakeFormData,
    selectedSkillBundleFile: helpers.selectedSkillBundleFile,
    isSkillBundleFilename: helpers.isSkillBundleFilename,
    buildSkillBundleInstallRequest: helpers.buildSkillBundleInstallRequest,
  };
  const script = new vm.Script(formHandlerSrc + '\n installSkillBundleFromForm();');
  script.runInNewContext(ctx);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls.showToast.length, 1);
  assert.equal(calls.showToast[0].type, 'success');
  assert.equal(calls.loadSkills, 1);
  assert.equal(input.value, '');
});

// The legacy configure panel clears submitted values and reloads the
// authoritative state whenever a write may have committed, so a retry never
// resubmits secrets whose stored state is unknown.
const configureStart = source.indexOf(
  '/** Categories whose write may have committed despite the failure. */',
);
const configureEnd = source.indexOf(
  '// Validate that a server-supplied OAuth URL is HTTPS before opening a popup.',
  configureStart,
);

assert.notEqual(configureStart, -1, 'configure handlers should exist');
assert.notEqual(configureEnd, -1, 'configure handlers should end before the OAuth URL helper');

const configureSource = source.slice(configureStart, configureEnd);

function configureHarness() {
  const inputs = [
    { disabled: false, name: 'token', type: 'text', value: 's3cret' },
    {
      disabled: false,
      name: 'endpoint:calendar',
      type: 'text',
      value: 'https://mail.example.com/caldav',
    },
  ];
  const overlay = { dataset: { submitting: 'true' } };
  const modal = { querySelectorAll: () => inputs };
  const calls = { fetch: [], toast: [] };
  const ctx = {
    CSS: { escape: (value) => value },
    document: {
      querySelector: (selector) => {
        if (selector === '.configure-overlay') return overlay;
        if (selector === '.configure-modal') return modal;
        return null;
      },
      querySelectorAll: (selector) =>
        selector === '.configure-modal input' ? inputs : [],
    },
    apiFetch: async (url, request) => {
      calls.fetch.push({ method: request?.method ?? 'GET', url });
      return { endpoints: [], secrets: [] };
    },
    showToast: (message, type) => calls.toast.push({ message, type }),
    btns: [{ disabled: false }],
    overlay,
  };
  return { calls, ctx, inputs, overlay };
}

const uncertainCategories = [
  'state_unknown',
  'write_indeterminate',
  'grant_cleanup_failed',
];

for (const category of uncertainCategories) {
  test(`handleConfigureFailureResponse clears inputs and reloads for ${category}`, async () => {
    const { calls, ctx, inputs, overlay } = configureHarness();
    const script = new vm.Script(`${configureSource}
handleConfigureFailureResponse(
  'jmap',
  { success: false, category: '${category}', message: 'Configuration failed', outcomes: [] },
  btns,
  overlay,
);`);
    script.runInNewContext(ctx);
    await new Promise((resolve) => setImmediate(resolve));

    assert.deepEqual(inputs.map((input) => input.value), ['', '']);
    assert.equal(
      calls.fetch.filter((call) => call.method === 'GET').length,
      1,
      'the stored state is reloaded',
    );
    assert.equal(calls.toast.length, 1);
    assert.equal(calls.toast[0].type, 'error');
    assert.equal(overlay.dataset.submitting, 'false');
  });
}

test('handleConfigureFailure clears inputs and reports an unknown outcome', async () => {
  const { calls, ctx, inputs, overlay } = configureHarness();
  ctx.error = new Error('boom');
  const script = new vm.Script(`${configureSource}
handleConfigureFailure('jmap', error, btns, overlay);`);
  script.runInNewContext(ctx);
  await new Promise((resolve) => setImmediate(resolve));

  assert.deepEqual(inputs.map((input) => input.value), ['', '']);
  assert.equal(calls.fetch.filter((call) => call.method === 'GET').length, 1);
  assert.equal(calls.toast.length, 1);
  assert.equal(calls.toast[0].type, 'error');
  assert.match(calls.toast[0].message, /^Outcome unknown: boom\./);
  assert.equal(overlay.dataset.submitting, 'false');
});

// The submit path and the overlay dismissal predicate are sliced separately so
// each test drives the real function without staging the whole modal DOM.
const submitStart = source.indexOf('function submitConfigureModal');
const submitEnd = source.indexOf(
  '/** Categories whose write may have committed despite the failure. */',
  submitStart,
);
assert.notEqual(submitStart, -1, 'submitConfigureModal should exist');
assert.notEqual(submitEnd, -1, 'configure handlers should follow the submit path');
const submitSource = source.slice(submitStart, submitEnd);

const dismissStart = source.indexOf(
  '/** Whether an overlay click should dismiss the configure panel. */',
);
const dismissEnd = source.indexOf('function renderConfigureModal', dismissStart);
assert.notEqual(dismissStart, -1, 'the overlay dismissal helper should exist');
assert.notEqual(dismissEnd, -1, 'the helper should end before the modal renderer');
const dismissSource = source.slice(dismissStart, dismissEnd);

test('collectConfigurePayload prefers a checked clear over a URL', () => {
  const fields = [
    {
      kind: 'endpoint',
      name: 'calendar',
      input: { value: 'https://mail.example.com/caldav' },
      clear: { checked: true },
    },
  ];
  const payload = new vm.Script(
    `${submitSource}\ncollectConfigurePayload(fields);`,
  ).runInNewContext({ fields, CSS: { escape: (value) => value } });

  assert.deepEqual(Array.from(payload.endpoints.clear), ['calendar']);
  assert.deepEqual(Object.entries(payload.endpoints.set), []);
});

test('submitConfigureModal does nothing while a submission is pending', () => {
  const calls = [];
  const overlay = { dataset: { submitting: 'true' } };
  const ctx = {
    document: {
      querySelector: (selector) =>
        selector === '.configure-overlay' ? overlay : null,
      querySelectorAll: () => [],
    },
    apiFetch: async (...args) => {
      calls.push(args);
      return {};
    },
    showToast: () => {},
  };
  new vm.Script(
    `${submitSource}\nsubmitConfigureModal('jmap', []);`,
  ).runInNewContext(ctx);

  assert.equal(calls.length, 0, 'a pending submission must not dispatch again');
  assert.equal(overlay.dataset.submitting, 'true');
});

test('an overlay click does not dismiss a pending configure panel', () => {
  const listeners = [];
  const overlay = {
    dataset: { submitting: 'true' },
    addEventListener: (type, listener) => listeners.push({ type, listener }),
  };
  let closed = 0;
  const close = () => {
    closed += 1;
  };
  new vm.Script(
    `${dismissSource}\nregisterConfigureOverlayDismissal(overlay, close);`,
  ).runInNewContext({ overlay, close });
  assert.equal(listeners.length, 1);
  assert.equal(listeners[0].type, 'click');

  listeners[0].listener({ target: overlay });
  assert.equal(closed, 0, 'a pending panel must not be dismissed');

  overlay.dataset.submitting = 'false';
  listeners[0].listener({ target: overlay });
  assert.equal(closed, 1, 'an idle panel closes on an overlay click');
});
