import {
  Component,
  EventEmitter,
  Input,
  Output,
  TemplateRef,
  ViewChild,
} from '@angular/core';
import {
  MappingInfo,
  mappingInfoLink,
  PersistencyService,
  ProjectRole,
  RevisionInfos,
  userCanCreate,
  userCanDownload,
  userCanEdit,
  userCanRename,
} from '../persistency.service';
import { EditDescriptionComponent } from '../edit-description/edit-description.component';
import {
  DownloadDialogComponent,
  IncludeDescendants,
} from '../download-dialog/download-dialog.component';
import {
  EMPTY_SERVER_INFO,
  ServerInfo,
  MappingMeta,
  DEFAULT_INCLUDE_DESCENDANTS,
  emptyMappingMeta,
} from '../mapping-data';
import * as ops from '../operations';
import { User } from '../auth.service';
import { MatTableDataSource } from '@angular/material/table';
import { MatSort } from '@angular/material/sort';
import { ApiService } from '../api.service';
import { ActivatedRoute, Router } from '@angular/router';
import { Title } from '@angular/platform-browser';
import { MatDialog } from '@angular/material/dialog';
import { MatSnackBar } from '@angular/material/snack-bar';
import { firstValueFrom } from 'rxjs';
import { AllTopics } from '../review';
import { SelectionModel } from '@angular/cdk/collections';
import {
  EditMetaComponent,
  EditMetaResult,
} from '../edit-meta/edit-meta.component';
import { MappingState } from '../mapping-state';
import { Mapping } from '../mapping';
import {
  EditMetasComponent,
  EditMetasResult,
} from '../edit-metas/edit-metas.component';
import {
  SelectMappingsDialogComponent,
  SelectMappingsResult,
} from '../select-mappings-dialog/select-mappings-dialog.component';
import { Messages } from '../messages';
import { EMPTY_FILTER, Facet, Filter, filterKey, matchesFilter } from '../filter';

@Component({
  selector: 'folder-mappings',
  templateUrl: './folder-mappings.component.html',
  styleUrls: ['./folder-mappings.component.scss'],
  standalone: false,
})
export class FolderMappingsComponent {
  @Input({ required: true }) user!: User;
  @Input({ required: true }) role!: ProjectRole;
  @Output() numMappings = new EventEmitter<number>();
  @ViewChild(MatSort) sort!: MatSort;

  serverInfo: ServerInfo = EMPTY_SERVER_INFO;
  folderName: string = '';
  newEventName: string = '';
  mappings: MappingInfo[] = [];
  latests: RevisionInfos = {};
  selectedMappings: MappingInfo[] = [];
  filter: Filter = EMPTY_FILTER;
  selection = new SelectionModel<MappingInfo>(true, []);
  dataSource: MatTableDataSource<MappingInfo> =
    new MatTableDataSource<MappingInfo>();

  DEFAULT_OPERATIONS = [
    new ops.SetIncludeDescendants(true),
    new ops.SetIncludeDescendants(false),
  ];
  operations: ops.Operation[] = [];

  constructor(
    private api: ApiService,
    private persistency: PersistencyService,
    private route: ActivatedRoute,
    private router: Router,
    private title: Title,
    private dialog: MatDialog,
    private snackbar: MatSnackBar
  ) { }

  async ngAfterViewInit() {
    this.serverInfo = await firstValueFrom(this.api.serverInfo());
    this.route.params.subscribe(async (params) => {
      this.folderName = params['folder'];
      await this.reload();
    });
  }

  async reload() {
    this.setFilter(EMPTY_FILTER);
    this.selection.clear();
    this.title.setTitle(`CodeMapper: Folder ${this.folderName}`);
    this.mappings = await firstValueFrom(
      this.persistency.projectMappingInfos(this.folderName)
    );
    this.latests = await firstValueFrom(
      this.persistency.projectLatestMappings(this.folderName)
    );
    this.numMappings.emit(this.mappings.length);
    this.dataSource.data = Object.values(this.mappings);
    this.dataSource.sort = this.sort;
    this.dataSource.filterPredicate = (info: MappingInfo, _filter: string) =>
      matchesFilter(
        this.filter,
        [
          info.mappingName,
          info.meta?.definition ?? '',
          info.meta.system + '_' + info.mappingName + '_' + info.meta.type,
        ].join('\n'),
        {
          system: info.meta?.system,
          type: info.meta?.type,
          project: info.meta?.projects ?? [],
        },
      );
    this.dataSource.sortingDataAccessor = (mapping0: any, property: string) => {
      let mapping = mapping0 as MappingInfo;
      switch (property) {
        // case 'descendants':
        //  return this.latests[mapping.mappingShortkey].meta.includeDescendants;
        case 'name':
          return mapping.mappingName;
        default:
          return mapping0[property] ?? mapping0.meta?.[property];
      }
    };
  }

  mappingsFacets = (): Facet[] => {
    let systems: Set<string> = new Set();
    let types: Set<string> = new Set();
    let projects: Set<string> = new Set();
    for (let mapping of this.mappings) {
      let system = mapping.meta?.system;
      if (system != null) {
        systems.add(system);
      }
      let type = mapping.meta?.type;
      if (type != null) {
        types.add(type);
      }
      for (let project of mapping.meta?.projects ?? []) {
        projects.add(project);
      }
    }
    let facet = (key: string, label: string, values: Set<string>): Facet => ({
      key,
      label,
      options: Array.from(values)
        .sort()
        .map((value) => ({ value, label: value, class: `tag ${value}` })),
    });
    return [
      facet('system', 'Systems', systems),
      facet('type', 'Types', types),
      facet('project', 'Projects', projects),
    ];
  };

  setFilter(filter: Filter) {
    this.filter = filter;
    this.dataSource.filter = filterKey(filter);
  }

  hasFacetFilter(key: string): boolean {
    return (this.filter.facets[key]?.length ?? 0) > 0;
  }

  isAllFilteredSelected() {
    return (
      this.dataSource.filteredData.length <= this.selection.selected.length &&
      this.dataSource.filteredData.every(
        (c) => this.selection.selected.indexOf(c) != -1
      )
    );
  }

  toggleSelectAll() {
    if (this.isAllFilteredSelected()) {
      this.selection.clear();
    } else {
      this.selectAll();
    }
  }

  selectAll() {
    this.dataSource.filteredData.forEach((row) => this.selection.select(row));
  }

  get selectedFilteredMappings(): MappingInfo[] {
    return Array.from(this.selection.selected).filter((m) =>
      this.dataSource.filteredData.some((m1) => m1.mappingName == m.mappingName)
    );
  }

  allDefaultStatus(mappings: MappingInfo[]): boolean {
    return mappings.every((info) => {
      let latest = this.latests[info.mappingShortkey!];
      return latest.version != null && info.status == null;
    });
  }

  async deleteSelectedMappings() {
    let names = this.selection.selected.map((c) => c.mappingName);
    if (
      !confirm(
        `Do you really want to delete ${names.length} mapping(s): ${names.join(
          ', '
        )}`
      )
    )
      return;
    let shortkeys = this.selection.selected.map((c) => c.mappingShortkey!);
    try {
      await this.persistency.deleteMappings(shortkeys);
    } catch (e) {
      this.snackbar.open((e as Error).toString(), 'Ok');
    } finally {
      this.reload();
    }
  }

  openDialog(templateRef: TemplateRef<any>) {
    this.dialog.open(templateRef, { width: '700px' });
  }

  openDownloadDialog(mappings: MappingInfo[]) {
    let data = {
      projectName: this.folderName,
      mappingConfigs: mappings.map((i) => i.mappingShortkey),
      mappings: Object.fromEntries(
        mappings.map((i) => [
          i.mappingShortkey,
          { name: i.mappingName, meta: i.meta },
        ])
      ),
      includeDescendants: IncludeDescendants.PerMapping,
      tags: this.serverInfo.defaultAllowedTags,
    };
    this.dialog.open(DownloadDialogComponent, { data, disableClose: true });
  }

  openMetaDataDialog(infos: MappingInfo[]) {
    if (infos.length == 1) {
      let info = infos[0];
      this.dialog
        .open(EditMetaComponent, {
          data: { name: info.mappingName, meta: info.meta },
        })
        .afterClosed()
        .subscribe(async (result: EditMetaResult) => {
          if (result) {
            try {
              await EditMetaComponent.save(
                info,
                this.persistency,
                info.mappingShortkey!,
                result
              );
            } catch (e) {
              let msg = `Could not save name or meta`;
              console.error(msg, e);
              alert(msg);
            }
          }
        });
    } else {
      this.dialog
        .open(EditMetasComponent)
        .afterClosed()
        .subscribe(async (result: EditMetasResult) => {
          if (!result) return;
          for (let info of infos) {
            let needsSave = false;
            for (let project of result.addProjects) {
              if (!info.meta.projects.includes(project)) {
                info.meta.projects.push(project);
                needsSave = true;
              }
            }
            for (let project of result.removeProjects) {
              if (info.meta.projects.includes(project)) {
                info.meta.projects = info.meta.projects.filter(
                  (p) => p != project
                );
                needsSave = true;
              }
            }
            if (needsSave) {
              let result: EditMetaResult = {
                name: info.mappingName,
                meta: info.meta,
              };
              try {
                await EditMetaComponent.save(
                  info,
                  this.persistency,
                  info.mappingShortkey!,
                  result
                );
                } catch (e) {
                let msg = `Could not save name or meta`;
                console.error(msg, e);
                alert(msg);
              }
            }
          }
        });
    }
  }

  async openCreateMappingDialog() {
    let meta: EditMetaResult | undefined = await firstValueFrom(
      this.dialog
        .open(EditMetaComponent, {
          data: {
            title: 'Create mapping: metadata',
            name: '',
            meta: emptyMappingMeta(),
            submit: 'Next',
          },
        })
        .afterClosed()
    );
    if (meta === undefined) return;
    let description: string | undefined = await firstValueFrom(
      this.dialog
        .open(EditDescriptionComponent, {
          data: {
            description: '',
            mappingName: meta.name,
            title: 'Create mapping: event definition form',
            submit: 'Next',
          },
          width: '1000px',
        })
        .afterClosed()
    );
    if (description === undefined) return;
    let initial = {
      mappingName: meta.name,
      folderName: this.folderName,
      meta: meta.meta,
      description,
    };
    this.router.navigate(['/mapping'], { state: { initial } });
  }

  async openCopyMappingsDialog() {
    let res: SelectMappingsResult | undefined = await firstValueFrom(
      this.dialog
        .open(SelectMappingsDialogComponent, {
          data: {
            title: 'Copy mappings',
            description:
              'Select one source folder and one or several mappings. Click Ok to copy them into the current folder.',
          },
        })
        .afterClosed()
    );
    if (res === undefined) return;
    this.selection.clear();
    let importedShortkeys = new Set<string>();
    for (let mappingInfo0 of res.mappingInfos) {
      let mappingInfo = await firstValueFrom(
        this.persistency.mappingInfo(mappingInfo0.mappingShortkey!),
      );
      if (!mappingInfo.mappingShortkey) throw Error("unreachable");
      let definitionOrName = mappingInfo.meta.definition ?? mappingInfo.mappingName;
      let description = `mapping ${definitionOrName} from folder ${res.folderName}`;
      try {
        let { info, mapping } = await firstValueFrom(
          this.persistency.loadLatestRevisionMapping(mappingInfo.mappingShortkey)
        );
        if (info.version == 0) {
          throw new Error(
            'The mapping is in legacy format, please save it before importing it'
          );
        }
        let shortkey = await this.persistency.createMapping(
          this.folderName,
          mappingInfo.mappingName,
          { ...mappingInfo.meta, projects: [] }
        );
        let summary = `Imported from folder ${this.folderName}`;
        await firstValueFrom(
          this.persistency.saveRevision(shortkey, mapping, summary)
        );
        if (mappingInfo.description) {
          await EditDescriptionComponent.save(this.persistency, shortkey, mappingInfo.description);
        }
        if (res.copyComments) {
          const rawTopics = await firstValueFrom(this.api.allTopics(mappingInfo.mappingShortkey));
          await firstValueFrom(this.api.saveAllTopics(shortkey, rawTopics));
        }

        importedShortkeys.add(shortkey);
        console.log(`Copied ${description}`, mappingInfo);
      } catch (error) {
        let msg = `Could not copy ${description}: ${(error as Error).message}`;
        console.error(msg, error);
        alert(msg);
      }
    }
    await this.reload();
    let mappingInfos = this.dataSource.data.filter(
      (info) =>
        info.mappingShortkey !== null &&
        importedShortkeys.has(info.mappingShortkey)
    );
    this.selection.setSelection(...mappingInfos);
    let message = `Imported ${importedShortkeys.size} mapping${importedShortkeys.size == 1 ? '' : 's'
      }`;
    this.snackbar.open(message, "Ok");
  }

  async newMapping(
    projectName: string,
    mappingName: string,
    meta: MappingMeta
  ) {
    let vocs0 = await firstValueFrom(this.api.vocabularies());
    let vers = await firstValueFrom(this.api.serverInfo());
    let vocabularies = Object.fromEntries(
      Object.values(vocs0)
        .filter((v) => vers.defaultVocabularies.includes(v.id))
        .map((v) => [v.id, v])
    );
    let info = {
      allowedTags: this.serverInfo.defaultAllowedTags,
      ignoreTermTypes: this.serverInfo.defaultIgnoreTermTypes,
      ignoreSemanticTypes: this.serverInfo.defaultIgnoreSemanticTypes,
      includeDescendants: DEFAULT_INCLUDE_DESCENDANTS,
    };
    let mapping = new MappingState(
      new Mapping(info, vocabularies, {}, {})
    );
    let initial = { mappingName, projectName, mapping, meta };
    this.router.navigate(['/mapping'], { state: { initial } });
  }

  mappingLink(mapping: MappingInfo) {
    return mappingInfoLink(mapping);
  }

  selectedMappingConfigs(): string[] {
    return this.selectedFilteredMappings.map((info) => info.mappingShortkey!);
  }

  localeDate(s: string) {
    let date = new Date(s);
    return date.toLocaleString();
  }

  get userCanDownload() {
    return userCanDownload(this.role);
  }

  get userCanRename() {
    return userCanRename(this.role);
  }

  get userCanEdit() {
    return userCanEdit(this.role);
  }

  get userCanCreate() {
    return userCanCreate(this.role);
  }

  canDownload() {
    return (
      this.userCanDownload &&
      this.selectedFilteredMappings.length != 0 &&
      this.selectedFilteredMappings.every(
        (i) => this.latests[i.mappingShortkey!]
      )
    );
  }
  async batchProcess(
    mappingInfos: MappingInfo[],
    operations: ops.Operation[],
    summary: string
  ) {
    for (let index in mappingInfos) {
      let shortkey = mappingInfos[index].mappingShortkey!;
      try {
        let { info, mapping } = await firstValueFrom(
          this.persistency.loadLatestRevisionMapping(shortkey)
        );
        if (info.version == 0) {
          console.warn('skip mapping in legacy format', mappingInfos[index]);
          continue;
        }
        let state = new MappingState(Mapping.fromData(mapping));
        let allTopics0 = await firstValueFrom(this.api.allTopics(shortkey));
        let allTopics = AllTopics.fromRaw(
          allTopics0,
          this.user.username,
          Object.keys(state.mapping.concepts)
        );
        console.log(
          'BATCH PROCESS',
          mappingInfos[index],
          info.version,
          mapping
        );
        let messages = new Messages();
        for (let op of operations) {
          console.log('BATCH OPERATION', shortkey, op);
          state.run(op, allTopics, messages);
          op.afterRunCallback();
        }
        let mappingSummary = summary;
        let message = messages.allToString();
        if (messages.isNonEmpty()) alert(message);
        if (message) mappingSummary += "\n\n" + message;
        if (operations.some((op) => op.saveReviewRequired)) {
          await firstValueFrom(
            this.api.saveAllTopics(shortkey, allTopics.toRaw())
          );
        }
        let newVersion = await firstValueFrom(
          this.persistency.saveRevision(
            shortkey,
            state.mapping,
            mappingSummary
          )
        );
        let newMappingInfo = await firstValueFrom(
          this.persistency.mappingInfo(shortkey)
        );
        Object.assign(mappingInfos[index], newMappingInfo);
        console.log('BATCH PROCESSED', mapping, newVersion);
      } catch (err) {
        console.error('could not load mapping', mappingInfos[index], err);
      }
    }
  }
}
