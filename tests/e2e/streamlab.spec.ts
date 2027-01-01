import path from 'node:path';
import { readFileSync } from 'node:fs';
import { test, expect, type Page, type Locator, type APIRequestContext } from '@playwright/test';

const fixture = (file: string) => path.resolve(__dirname, '../fixtures', file);

async function videos(request: APIRequestContext) {
  const response = await request.get('/api/videos');
  expect(response.ok()).toBe(true);
  return response.json();
}

async function streamState(request: APIRequestContext, id: number) {
  const response = await request.get(`/api/streams/${id}`);
  expect(response.ok()).toBe(true);
  return (await response.json()).state;
}

// Accept standard native elements and the equivalent accessible React control.
function nav(page: Page, name: RegExp) {
  return page.getByRole('link', { name, exact: true })
    .or(page.getByRole('button', { name, exact: true }))
    .or(page.getByRole('tab', { name, exact: true }));
}

function control(scope: Page | Locator, name: RegExp) {
  return scope.getByRole('button', { name });
}

async function upload(page: Page, filenames: string[]) {
  const input = page.locator('input[type=file]').first();
  if (await input.count()) {
    await input.setInputFiles(filenames.map(fixture));
    return;
  }
  const [chooser] = await Promise.all([
    page.waitForEvent('filechooser'),
    control(page, /upload|choose videos|add videos/i).first().click(),
  ]);
  await chooser.setFiles(filenames.map(fixture));
}

test('upload, partial failure, publish, copy, HLS preview, restart and stop', async ({ page, request }) => {
  const previewRequests: string[] = [];
  page.on('request', (sent) => {
    if (new URL(sent.url()).pathname.startsWith('/api/preview/')) {
      previewRequests.push(sent.url());
    }
  });
  await page.goto('/');
  if (!await page.locator('input[type=file]').count()) {
    const library = nav(page, /^(?:video )?library$/i);
    if (await library.count()) {
      await library.first().click();
    }
  }

  const uploaded = page.waitForResponse((response) =>
    response.request().method() === 'POST' && new URL(response.url()).pathname === '/api/videos');
  await upload(page, ['cam-01.mp4', 'corrupted.mp4']);
  const response = await uploaded;
  expect(response.status()).toBe(201);
  const batch = await response.json();
  expect(batch.videos).toHaveLength(1);
  expect(batch.errors).toEqual([expect.objectContaining({ filename: 'corrupted.mp4' })]);
  await expect(page.getByText(/corrupted\.mp4/).first()).toBeVisible();
  const [video] = batch.videos;

  const cameras = nav(page, /^(?:rtsp )?cameras$/i);
  if (await cameras.count()) {
    await cameras.first().click();
  }
  await expect(page.getByText(video.camera_name, { exact: true }).first()).toBeVisible();
  expect(previewRequests).toHaveLength(0);

  await control(page, /^start(?: stream| camera)?$/i).first().click();
  await expect.poll(() => streamState(request, video.id)).toBe('streaming');
  await expect(page.getByText(/^streaming$/i).first()).toBeVisible();
  expect(previewRequests).toHaveLength(0);

  await control(page, /copy(?: rtsp)?(?: url| link)?/i).first().click();
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe(video.stream.rtsp_url);

  await control(page, /^(?:open |play |start )?preview$/i).first().click();
  await expect.poll(() => previewRequests.length).toBeGreaterThan(0);
  const media = page.locator('video').first();
  await expect(media).toBeVisible();
  await expect.poll(
    () => media.evaluate((element: HTMLVideoElement) => {
      const quality = element.getVideoPlaybackQuality();
      return element.videoWidth > 0 && element.currentTime > 0 &&
        quality.totalVideoFrames > quality.droppedVideoFrames;
    }),
    { timeout: 30000 },
  ).toBe(true);

  const dismiss = control(page, /close preview|stop preview|hide preview|^close$/i);
  if (await dismiss.count()) {
    await dismiss.first().click();
  }
  const [restarted] = await Promise.all([
    page.waitForResponse((reply) =>
      reply.request().method() === 'POST' &&
      new URL(reply.url()).pathname === `/api/streams/${video.id}/restart`),
    control(page, /^restart(?: stream| camera)?$/i).first().click(),
  ]);
  expect(restarted.ok()).toBe(true);
  await expect.poll(() => streamState(request, video.id)).toBe('streaming');
  await control(page, /^stop(?: stream| camera)?$/i).first().click();
  await expect.poll(() => streamState(request, video.id)).toBe('stopped');
  await expect(page.getByText(/^stopped$/i).first()).toBeVisible();
});

test('library and settings reflect persisted backend data after reload', async ({ page, request }) => {
  const response = await request.post('/api/videos', {
    multipart: {
      files: {
        name: 'persistent-camera.mp4',
        mimeType: 'video/mp4',
        buffer: readFileSync(fixture('video-only.mp4')),
      },
    },
  });
  expect(response.status()).toBe(201);
  const [video] = (await response.json()).videos;
  const name = 'North Loading Bay';
  const updated = await request.patch(`/api/videos/${video.id}`, { data: { camera_name: name } });
  expect(updated.ok()).toBe(true);

  await page.goto('/');
  const cameras = nav(page, /^(?:rtsp )?cameras$/i);
  if (await cameras.count()) {
    await cameras.first().click();
  }
  await expect(page.getByText(name, { exact: true }).first()).toBeVisible();
  await page.reload();
  if (await cameras.count()) {
    await cameras.first().click();
  }
  await expect(page.getByText(name, { exact: true }).first()).toBeVisible();

  const library = nav(page, /^(?:video )?library$/i);
  await library.first().click();
  await expect(page.getByText('persistent-camera.mp4', { exact: true }).first()).toBeVisible();
  await nav(page, /^settings$/i).first().click();
  const settingsResponse = await request.get('/api/settings');
  expect(settingsResponse.ok()).toBe(true);
  const { advertised_host: host } = await settingsResponse.json();
  const hostControl = page.getByRole('combobox', { name: /host|address|interface/i })
    .or(page.getByRole('textbox', { name: /host|address|interface/i }));
  await expect(hostControl.first()).toBeVisible();
  await expect.poll(async () =>
    hostControl.first().evaluate((input) => {
      if (input instanceof HTMLInputElement || input instanceof HTMLSelectElement) {
        return input.value;
      }
      return input.textContent;
    })
  ).toContain(host);
});

test.afterEach(async ({ request }) => {
  for (const video of await videos(request)) {
    const response = await request.delete(`/api/videos/${video.id}`);
    expect(response.status()).toBe(204);
  }
});
