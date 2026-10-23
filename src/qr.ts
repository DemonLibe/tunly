import jsQR from "jsqr";

/** Распознаёт QR-код на изображении (скриншот, фото, файл). */
export async function decodeQr(image: Blob): Promise<string | null> {
  const bitmap = await createImageBitmap(image);
  // Большие фото уменьшаем: jsQR медленный, а QR на них и так крупный.
  const scale = Math.min(1, 2000 / Math.max(bitmap.width, bitmap.height));
  const width = Math.round(bitmap.width * scale);
  const height = Math.round(bitmap.height * scale);

  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return null;
  ctx.drawImage(bitmap, 0, 0, width, height);
  bitmap.close();

  const { data } = ctx.getImageData(0, 0, width, height);
  return jsQR(data, width, height, { inversionAttempts: "attemptBoth" })?.data ?? null;
}
