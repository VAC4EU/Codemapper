import type { CodeInVersions } from './generated/CodeInVersions';

/** Object to collect messages from running operations  */
export class Messages {
  private messages: Message[] = [];
  heading: string | null = null;
  addNonEmpty(message: Message) {
    if (message.nonEmpty()) {
      this.messages.push(message);
    }
  }
  isNonEmpty() {
    return this.messages.length > 0;
  }
  hasWarnings() {
    return this.messages.some(w => w.isWarning());
  }
  all(): Message[] {
    return this.messages;
  }
  allToString() {
    return [this.heading, ...this.messages.map((w) => w.toString())]
      .filter((s) => s)
      .join('\n\n');
  }
}

export abstract class Message {
  abstract nonEmpty(): boolean;
  abstract isWarning(): boolean;
  abstract toString(): String;
  /** A short, one-line description, for a collapsed view. */
  abstract summary(): string;
  /** One line per affected code, for an expanded view. */
  abstract details(): string[];
}

function codeLine({ vocId, codeId, versions }: CodeInVersions): string {
  return `${vocId}: ${codeId} (${versions.join(', ')})`;
}

/** Codes that changed in the same way, `what` completes "N codes ..." */
export class CodeVersionsMessage implements Message {
  constructor(
    private codes: CodeInVersions[],
    private warning: boolean,
    private what: string,
    private explanation: string = '',
  ) {}
  nonEmpty() {
    return this.codes.length > 0;
  }
  isWarning() {
    return this.warning;
  }
  summary(): string {
    let n = this.codes.length;
    return `${n} code${n == 1 ? '' : 's'} ${this.what}`;
  }
  details(): string[] {
    return this.codes.map(codeLine);
  }
  toString(): string {
    let lines = [`${this.summary()}:`, ...this.details().map((l) => `- ${l}`)];
    if (this.explanation) lines.push(this.explanation);
    return lines.join('\n');
  }
}

/** Custom codes that the database has in a version */
export class NormalizedMessage extends CodeVersionsMessage {
  constructor(codes: CodeInVersions[]) {
    super(
      codes,
      false,
      'became regular codes (previously custom)',
      'They were already used in the mapping, and are available in the new version of the vocabulary.',
    );
  }
}

/** Regular codes that the database lacks in a version */
export class RemovedMessage extends CodeVersionsMessage {
  constructor(codes: CodeInVersions[]) {
    super(
      codes,
      true,
      'no longer available, removed',
      'This might be due to an error in the vocabulary or an obsolete code.',
    );
  }
}

/** Free lines under a summary */
export class LinesMessage implements Message {
  constructor(
    private summaryLine: string,
    private lines: string[],
    private warning: boolean,
  ) {}
  nonEmpty() {
    return this.lines.length > 0;
  }
  isWarning() {
    return this.warning;
  }
  summary(): string {
    return this.summaryLine;
  }
  details(): string[] {
    return this.lines;
  }
  toString(): string {
    return [`${this.summaryLine}:`, ...this.lines.map((l) => `- ${l}`)].join('\n');
  }
}
