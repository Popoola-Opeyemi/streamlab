import path from 'node:path';
import { test, expect, type Page, type APIRequestContext } from '@playwright/test';

const fixture = (file: string) => path.resolve(process.env.FIXTURES_DIR || path.join(__dirname, '../fixtures'), file);

async function streamState(request: APIRequestContext, id: number) {
  const response = await request.get(`/api/streams/${id}`);
  expect(response.ok()).toBe(true);
  return (await response.json()).state;
}

async function upload(page: Page, ...filenames: string[]) {
  const response = page.waitForResponse((reply) =>
    reply.request().method() === 'POST' && new URL(reply.url()).pathname === '/api/videos');
  await page.getByTestId('upload-input').setInputFiles(filenames.map(fixture));
  const result = await response;
  expect(result.status()).toBe(201);
  return result.json();
}

async function chooseAction(page: Page, cameraName: string, action: string) {
  await page.getByRole('button', { name: `Actions for ${cameraName}`, exact: true }).click();
  await page.getByRole('menuitem', { name: action, exact: true }).click();
}

test('multiple cameras, RTSP addresses, search, status filter and details', async ({ page }) => {
  await page.goto('/');
  const batch = await upload(page, 'cam-02.mp4', 'cam-03.mp4');
  expect(batch.errors).toEqual([]);
  expect(batch.videos).toHaveLength(2);
  const [first, second] = batch.videos;
  const table = page.getByRole('table', { name: 'Cameras' });
  const firstRow = table.getByTestId(`video-row-${first.id}`);
  const secondRow = table.getByTestId(`video-row-${second.id}`);
  expect(first.stream.rtsp_url).not.toBe(second.stream.rtsp_url);
  for (const camera of batch.videos) {
    const row = table.getByTestId(`video-row-${camera.id}`);
    await expect(row).toContainText(camera.filename);
    await expect(row.getByText(camera.stream.rtsp_url, { exact: true })).toBeVisible();
  }
  const search = page.getByRole('searchbox', { name: 'Search cameras' });
  await search.fill(first.filename);
  await expect(firstRow).toBeVisible();
  await expect(secondRow).toHaveCount(0);
  await search.clear();
  await expect(secondRow).toBeVisible();

  await firstRow.getByRole('button', { name: `Start ${first.camera_name}` }).click();
  await expect(firstRow.getByTestId(`status-${first.id}`)).toHaveText('Streaming');
  const filter = page.getByLabel('Filter by status');
  await filter.selectOption('active');
  await expect(firstRow).toBeVisible();
  await expect(secondRow).toHaveCount(0);
  await filter.selectOption('stopped');
  await expect(firstRow).toHaveCount(0);
  await expect(secondRow).toBeVisible();
  await chooseAction(page, second.camera_name, 'View details');
  const details = page.getByRole('dialog', { name: 'Stream details and settings' });
  await expect(details).toContainText(second.stream.rtsp_url);
  await details.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(details).toBeHidden();
});

test('upload, partial failure, publish, copy, HLS preview, restart and stop', async ({ page, request }) => {
  const previewRequests: string[] = [];
  page.on('request', (sent) => {
    if (new URL(sent.url()).pathname.startsWith('/api/preview/')) {
      previewRequests.push(sent.url());
    }
  });
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Camera streams' })).toBeVisible();
  const batch = await upload(page, 'cam-01.mp4', 'corrupted.mp4');
  expect(batch.videos).toHaveLength(1);
  expect(batch.errors).toEqual([expect.objectContaining({ filename: 'corrupted.mp4' })]);
  await expect(page.getByRole('alert').getByText(/corrupted\.mp4/)).toBeVisible();
  const [video] = batch.videos;
  const row = page.getByTestId(`video-row-${video.id}`);
  const status = row.getByTestId(`status-${video.id}`);
  await expect(row.getByText(video.camera_name, { exact: true })).toBeVisible();
  expect(previewRequests).toHaveLength(0);

  await row.getByRole('button', { name: `Start ${video.camera_name}`, exact: true }).click();
  await expect.poll(() => streamState(request, video.id)).toBe('streaming');
  await expect(status).toHaveText('Streaming');
  expect(previewRequests).toHaveLength(0);

  await row.getByTestId(`copy-url-${video.id}`).click();
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe(video.stream.rtsp_url);

  await chooseAction(page, video.camera_name, 'Preview');
  await expect.poll(() => previewRequests.length).toBeGreaterThan(0);
  const dialog = page.getByRole('dialog', { name: video.camera_name, exact: true });
  const media = dialog.locator('video');
  await expect(media).toBeVisible();
  await expect.poll(
    () => media.evaluate((element: HTMLVideoElement) => {
      const quality = element.getVideoPlaybackQuality();
      return element.videoWidth > 0 && element.currentTime > 0 &&
        quality.totalVideoFrames > quality.droppedVideoFrames;
    }),
    { timeout: 35000 },
  ).toBe(true);
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();

  const [restarted] = await Promise.all([
    page.waitForResponse((reply) =>
      reply.request().method() === 'POST' &&
      new URL(reply.url()).pathname === `/api/streams/${video.id}/restart`),
    chooseAction(page, video.camera_name, 'Restart'),
  ]);
  expect(restarted.ok()).toBe(true);
  await expect.poll(() => streamState(request, video.id)).toBe('streaming');
  await expect(status).toHaveText('Streaming');
  await row.getByRole('button', { name: `Stop ${video.camera_name}`, exact: true }).click();
  await expect.poll(() => streamState(request, video.id)).toBe('stopped');
  await expect(status).toHaveText('Stopped');
});

test('rename and network settings persist through reload, with stable camera path', async ({ page, request }) => {
  await page.goto('/');
  const batch = await upload(page, 'video-only.mp4');
  expect(batch.errors).toEqual([]);
  expect(batch.videos).toHaveLength(1);
  const [video] = batch.videos;
  const row = page.getByTestId(`video-row-${video.id}`);

  await chooseAction(page, video.camera_name, 'Rename');
  const rename = page.getByRole('dialog', { name: 'Rename camera', exact: true });
  const name = 'North Loading Bay';
  const filename = 'loading-bay.mp4';
  await rename.getByLabel('Camera name').fill(name);
  await rename.getByLabel('Display filename').fill(filename);
  await rename.getByRole('button', { name: 'Save changes' }).click();
  await expect(row.getByText(name, { exact: true })).toBeVisible();
  await expect(row.getByText(filename, { exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Network settings' }).click();
  const network = page.getByRole('dialog', { name: 'Network Configuration' });
  const current = await request.get('/api/settings');
  expect(current.ok()).toBe(true);
  const settings = await current.json();
  const advertisedHost = network.getByLabel('Advertised host');
  await expect(advertisedHost).toHaveValue(settings.advertised_host);
  const newHost = settings.advertised_host === '127.0.0.2' ? '127.0.0.1' : '127.0.0.2';
  await advertisedHost.fill(newHost);
  await network.getByRole('button', { name: 'Save address' }).click();
  await expect(network).toBeHidden();

  await page.reload();
  await expect(row.getByText(name, { exact: true })).toBeVisible();
  await expect(row.getByText(filename, { exact: true })).toBeVisible();
  const response = await request.get(`/api/streams/${video.id}`);
  expect(response.ok()).toBe(true);
  const stream = await response.json();
  expect(stream.path).toBe(video.stream.path);
  expect(new URL(stream.rtsp_url).hostname).toBe(newHost);
  expect(stream.local_rtsp_url).toBe(video.stream.local_rtsp_url);
  await page.getByRole('button', { name: 'Network settings' }).click();
  await expect(advertisedHost).toHaveValue(newHost);
  await network.getByRole('button', { name: 'Close', exact: true }).click();

  await chooseAction(page, name, 'Delete camera');
  await page.getByRole('dialog', { name: `Delete ${name}?`, exact: true })
    .getByRole('button', { name: 'Delete camera', exact: true }).click();
  await expect(row).toHaveCount(0);
  expect((await request.get(`/api/videos/${video.id}`)).status()).toBe(404);
});

test.afterEach(async ({ request }) => {
  const response = await request.get('/api/videos');
  expect(response.ok()).toBe(true);
  for (const video of await response.json()) {
    const deleted = await request.delete(`/api/videos/${video.id}`);
    expect(deleted.status()).toBe(204);
  }
});
