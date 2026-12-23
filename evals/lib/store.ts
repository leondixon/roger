import { randomUUID } from 'node:crypto';
import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import type { ContestantId, GradeRecord, GuessRecord, JudgeId, PairPlan, RunRecord, VoidRecord } from '../types';

export class Store {
  constructor(readonly dir: string) {
    for (const name of ['runs', 'grades', 'guesses', 'transcripts']) mkdirSync(path.join(dir, name), { recursive: true });
  }

  saveRun(run: RunRecord): void {
    this.write(this.runFile(run.caseId, run.contestant, run.trial), run);
  }

  hasRun(caseId: string, contestant: ContestantId, trial: number): boolean {
    return existsSync(this.runFile(caseId, contestant, trial));
  }

  allRuns(): RunRecord[] {
    return this.readAll<RunRecord>('runs');
  }

  addVoid(record: VoidRecord): void {
    appendFileSync(path.join(this.dir, 'voids.ndjson'), `${JSON.stringify(record)}\n`);
  }

  allVoids(): VoidRecord[] {
    const file = path.join(this.dir, 'voids.ndjson');
    if (!existsSync(file)) return [];
    return readFileSync(file, 'utf8').split('\n').filter(Boolean).map((line) => JSON.parse(line) as VoidRecord);
  }

  savePairs(pairs: PairPlan[]): void {
    this.write(path.join(this.dir, 'pairs.json'), pairs);
  }

  loadPairs(): PairPlan[] | null {
    const file = path.join(this.dir, 'pairs.json');
    return existsSync(file) ? this.read<PairPlan[]>(file) : null;
  }

  saveGrade(grade: GradeRecord): void {
    this.write(this.judgedFile('grades', grade.pairId, grade.judge), grade);
  }

  hasGrade(pairId: string, judge: JudgeId): boolean {
    return existsSync(this.judgedFile('grades', pairId, judge));
  }

  allGrades(): GradeRecord[] {
    return this.readAll<GradeRecord>('grades');
  }

  saveGuess(guess: GuessRecord): void {
    this.write(this.judgedFile('guesses', guess.pairId, guess.judge), guess);
  }

  hasGuess(pairId: string, judge: JudgeId): boolean {
    return existsSync(this.judgedFile('guesses', pairId, judge));
  }

  allGuesses(): GuessRecord[] {
    return this.readAll<GuessRecord>('guesses');
  }

  transcriptPath(name: string): string {
    return path.join(this.dir, 'transcripts', name);
  }

  private runFile(caseId: string, contestant: ContestantId, trial: number): string {
    return path.join(this.dir, 'runs', `${caseId}.${contestant}.${trial}.json`);
  }

  private judgedFile(kind: 'grades' | 'guesses', pairId: string, judge: JudgeId): string {
    return path.join(this.dir, kind, `${pairId}.${judge}.json`);
  }

  private read<T>(file: string): T {
    return JSON.parse(readFileSync(file, 'utf8')) as T;
  }

  private readAll<T>(kind: string): T[] {
    const dir = path.join(this.dir, kind);
    return readdirSync(dir)
      .filter((name) => name.endsWith('.json'))
      .sort()
      .map((name) => this.read<T>(path.join(dir, name)));
  }

  // Rename is atomic, so an interrupted run never leaves a half-written record to resume from.
  private write(file: string, value: unknown): void {
    const temp = `${file}.${randomUUID()}.tmp`;
    writeFileSync(temp, `${JSON.stringify(value, null, 2)}\n`);
    renameSync(temp, file);
  }
}
