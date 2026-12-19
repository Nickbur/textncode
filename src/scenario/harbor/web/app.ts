type Berth = { number: number; depth: number; length: number };

const list = document.querySelector<HTMLUListElement>('#berths')!;

export const load = async (day: string): Promise<Berth[]> => {
  const response = await fetch(`/berths?on=${day}`);
  if (!response.ok) {
    throw new Error(`The harbour office answered ${response.status}`);
  }
  return response.json();
};

const show = (berths: Berth[]) => {
  list.replaceChildren(
    ...berths.map((berth) => {
      const row = document.createElement('li');
      row.textContent = `${berth.number}: ${berth.depth.toFixed(1)} m`;
      return row;
    }),
  );
};

load(new Date().toISOString().slice(0, 10)).then(show);
