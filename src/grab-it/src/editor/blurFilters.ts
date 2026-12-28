import Konva from "konva";

type Filter = (this: Konva.Node, image: ImageData) => void;

function keepingAlpha(filter: Filter): Filter {
  return function (image) {
    const { data } = image;
    const alpha = new Uint8ClampedArray(data.length / 4);
    for (let i = 0; i < alpha.length; i += 1) alpha[i] = data[i * 4 + 3];
    filter.call(this, image);
    for (let i = 0; i < alpha.length; i += 1) data[i * 4 + 3] = alpha[i];
  };
}

export const smoothFilter = keepingAlpha(Konva.Filters.Blur as Filter);
export const pixelateFilter = keepingAlpha(Konva.Filters.Pixelate as Filter);
