// Independent live HTTP acceptance for the generated browser client.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createServer } from 'node:http';

const binary = resolve(process.argv[2]);
const root = await mkdtemp(join(tmpdir(), 'composer-api-'));
let requests = 0;
const server = createServer(async (req, res) => {
  requests++;
  res.setHeader('Content-Type', 'application/json');
  if (req.url === '/api/items' && req.method === 'POST') {
    let data = '';
    for await (const chunk of req) data += chunk;
    const body = JSON.parse(data);
    assert.deepEqual(body, { label: 'notebook' });
    res.end(JSON.stringify({ id: 7, active: true }));
  } else if (req.url === '/api/bad') {
    res.end(JSON.stringify({ id: 'wrong' }));
  } else {
    res.statusCode = 503;
    res.end('{}');
  }
});
try {
  const endpoints = [
    { name: 'create_item', path: '/api/items', method: 'POST', request: { label: 'text' }, response: { id: 'integer', active: 'boolean' } },
    { name: 'bad', path: '/api/bad', method: 'GET', response: { id: 'integer' } },
    { name: 'unavailable', path: '/api/unavailable', method: 'GET', response: { id: 'integer' } },
  ];
  const spec = join(root, 'endpoints.json');
  await writeFile(spec, JSON.stringify(endpoints));
  const bindings = JSON.parse(execFileSync(binary, [spec], { encoding: 'utf8', timeout: 10000 }));
  const generated = join(root, 'client.mts');
  await writeFile(generated, bindings.typescript);
  await new Promise((ok, fail) => { server.once('error', fail); server.listen(0, '127.0.0.1', ok); });
  const nativeFetch = globalThis.fetch;
  const origin = 'http://127.0.0.1:' + server.address().port;
  // Node requires absolute URLs; emulate browser resolution on the test origin.
  globalThis.fetch = (path, opts) => {
    assert.ok(path.startsWith('/api/'));
    return nativeFetch(new URL(path, origin), opts);
  };
  try {
    const client = await import(pathToFileURL(generated).href);
    assert.deepEqual(await client.call_create_item({ label: 'notebook' }), { id: 7, active: true });
    await assert.rejects(client.call_create_item({ label: 7 }), /Invalid request/);
    assert.equal(requests, 1);
    await assert.rejects(client.call_bad(), /Invalid response/);
    await assert.rejects(client.call_unavailable(), /Unexpected HTTP status/);
    assert.equal(requests, 3);
    assert.equal(bindings.openapi.paths['/api/items'].post.operationId, 'create_item');
    console.log('Live generated client: valid POST, request rejection, response rejection, HTTP error PASS');
  } finally {
    globalThis.fetch = nativeFetch;
  }
} finally {
  server.closeAllConnections();
  await new Promise(ok => server.close(ok));
  await rm(root, { recursive: true, force: true });
}
