import { Component, EventEmitter, Input, Output } from '@angular/core';
import {
  CodeLinks,
  Codes,
  Concepts,
  EMPTY_SERVER_INFO,
  Indexing,
  ServerInfo,
  Vocabularies,
} from '../mapping-data';
import { ApiService, ImportedMapping, TypesInfo } from '../api.service';
import { AllTopics } from '../review';
import { MappingInfo } from '../persistency.service';

export interface StartData {
  vocabularies?: Vocabularies;
  concepts?: Concepts;
  codes?: Codes;
  unassigned?: CodeLinks;
  allTopics?: AllTopics;
  importWarning?: string;
}

@Component({
    selector: 'start-mapping',
    templateUrl: './start-mapping.component.html',
    styleUrls: ['./start-mapping.component.scss'],
    standalone: false
})
export class StartMappingComponent {
  mode: string = 'edf';

  @Input({ required: true }) vocIds: string[] = [];
  @Input({ required: true }) serverInfo!: ServerInfo;
  @Input({ required: true }) mappingInfo!: MappingInfo;
  @Output() start = new EventEmitter<StartData>();

  constructor(private apiService: ApiService) {}

  async ngOnInit() {}

  setStartEmpty() {
    this.start.emit({});
  }

  async setStartIndexing(indexing: Indexing) {
    let { concepts, codes } = await this.apiService.concepts(
      indexing.selected,
      this.vocIds,
      this.typesInfo(this.serverInfo)
    );
    let data: StartData = {
      concepts,
      codes,
    };
    this.start.emit(data);
  }

  setImportedMapping(imported: ImportedMapping) {
    let data: StartData = {
      vocabularies: imported.mapping.vocabularies,
      concepts: imported.mapping.concepts,
      codes: imported.mapping.codes,
      unassigned: imported.mapping.unassigned,
      allTopics: AllTopics.fromRaw(
        imported.allTopics,
        null,
        Object.keys(imported.mapping.concepts)
      ),
    };
    this.start.emit(data);
  }

  typesInfo(info: ServerInfo): TypesInfo {
    return {
      ignoreSemanticTypes: info.defaultIgnoreSemanticTypes,
      ignoreTermTypes: info.defaultIgnoreTermTypes,
    };
  }
}
