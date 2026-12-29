export function greet(name: string): string {
  return `hi ${name}`;
}

export function later(ms: number, done: (text: string) => void): void {
  setTimeout(() => done('later'), ms);
}

export async function sum(a: number, b: number): Promise<number> {
  await new Promise<void>((resolve) => setTimeout(resolve, 5));
  return a + b;
}
