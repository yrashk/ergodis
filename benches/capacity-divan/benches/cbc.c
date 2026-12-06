#include <Cbc_C_Interface.h>
#include <float.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Rust supplies positive fixture sizes and one value per column in every array. */
int capacity_cbc_solve(int columns, const double *weights, const double *objective,
                       double capacity, int fixed_count, double seconds,
                       double *solution, double *score) {
    const int rows = fixed_count < 0 ? 1 : 2;
    const size_t entries = (size_t)columns * (size_t)rows;
    CoinBigIndex *starts = calloc((size_t)columns + 1, sizeof(*starts));
    int *indices = malloc(entries * sizeof(*indices));
    double *coefficients = malloc(entries * sizeof(*coefficients));
    double *upper = malloc((size_t)columns * sizeof(*upper));
    int result = 1;

    if (starts && indices && coefficients && upper) {
        for (int col = 0; col < columns; ++col) {
            const size_t entry = (size_t)col * (size_t)rows;
            starts[col] = (CoinBigIndex)entry;
            indices[entry] = 0;
            coefficients[entry] = weights[col];
            upper[col] = 1.0;
            if (rows == 2) {
                indices[entry + 1] = 1;
                coefficients[entry + 1] = 1.0;
            }
        }
        starts[columns] = (CoinBigIndex)entries;
        const double row_lower[] = {-DBL_MAX, (double)fixed_count};
        const double row_upper[] = {capacity, (double)fixed_count};
        Cbc_Model *model = Cbc_newModel();
        Cbc_loadProblem(model, columns, rows, starts, indices, coefficients,
                        NULL, upper, objective, row_lower, row_upper);
        for (int col = 0; col < columns; ++col) {
            Cbc_setInteger(model, col);
        }
        Cbc_setObjSense(model, -1.0);
        Cbc_setLogLevel(model, 0);
        Cbc_setParameter(model, "logLevel", "0");
        Cbc_setParameter(model, "threads", "0");
        Cbc_setParameter(model, "timeMode", "elapsed");
        Cbc_setAllowableGap(model, 0.0);
        Cbc_setAllowableFractionGap(model, 0.0);
        Cbc_setMaximumSeconds(model, seconds);

        const int solve_status = Cbc_solve(model);
        const int optimal = Cbc_isProvenOptimal(model);
        const double *best = Cbc_bestSolution(model);
        if (optimal && !best) {
            best = Cbc_getColSolution(model);
        }
        result = 2;
        if (optimal && best) {
            memcpy(solution, best, (size_t)columns * sizeof(*solution));
            *score = Cbc_getObjValue(model);
            result = 0;
        } else {
            fprintf(stderr, "CBC no optimal witness (solve=%d, status=%d, secondary=%d, fixed_count=%d)\n",
                    solve_status, Cbc_status(model), Cbc_secondaryStatus(model), fixed_count);
        }
        Cbc_deleteModel(model);
    }

    free(upper);
    free(coefficients);
    free(indices);
    free(starts);
    return result;
}
